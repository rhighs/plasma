import { afterEach, expect, test } from "bun:test"
import { RGBA } from "@opentui/core"
import { MarkdownToken, SyntaxToken, themeModes } from "@supercode/theme/tui"
import {
  allThemes,
  builtinTheme,
  parseTheme,
  resolveThemeDocument,
  setCustomThemes,
} from "../../src/theme"
import { supercodeV2, v1Themes } from "../fixture/themes"

const palette = {
  "supercode-dark": { mode: "dark", background: "#0B0C0E", text: "#FAFAF8", muted: "#A1A1AA", accent: "#3D5AFE" },
  "supercode-light": { mode: "light", background: "#FAFAF8", text: "#18181B", muted: "#71717A", accent: "#3D5AFE" },
} as const
const names = Object.keys(palette) as (keyof typeof palette)[]

afterEach(() => setCustomThemes({}))

test.each(names)("%s resolves every token to a color in exactly its own mode", (name) => {
  const doc = builtinTheme(name)
  const theme = resolveThemeDocument(doc, palette[name].mode)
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

  expect(themeModes(doc)).toEqual([palette[name].mode])
  expect(leaves.length).toBeGreaterThan(80)
  leaves.forEach((val) => expect(val).toBeInstanceOf(RGBA))
  expect(Object.keys(theme.syntax).toSorted()).toEqual([...SyntaxToken.literals].toSorted())
  expect(Object.keys(theme.markdown).toSorted()).toEqual([...MarkdownToken.literals].toSorted())
  expect(theme.categorical.length).toBeGreaterThan(0)
})

test.each(names)("%s maps background, text and accent to the palette", (name) => {
  const theme = resolveThemeDocument(builtinTheme(name), palette[name].mode)

  expect(hex(theme.background.base)).toBe(palette[name].background.toLowerCase())
  expect(hex(theme.text.base)).toBe(palette[name].text.toLowerCase())
  expect(hex(theme.text.muted)).toBe(palette[name].muted.toLowerCase())
  expect(hex(theme.hue.accent[200])).toBe(palette[name].accent.toLowerCase())
})

test.each(names)("%s meets text contrast on its background", (name) => {
  const theme = resolveThemeDocument(builtinTheme(name), palette[name].mode)

  expect(contrast(theme.text.base, theme.background.base)).toBeGreaterThanOrEqual(4.5)
  expect(contrast(theme.text.muted, theme.background.base)).toBeGreaterThanOrEqual(3)
  expect(contrast(theme.text.base, theme.background.raised.base)).toBeGreaterThanOrEqual(4.5)
  expect(contrast(theme.text.muted, theme.background.raised.base)).toBeGreaterThanOrEqual(3)
  expect(
    contrast(theme.text.action.primary.focused, theme.background.action.primary.focused),
  ).toBeGreaterThanOrEqual(4.5)
  expect(contrast(theme.text.feedback.info.base, theme.background.base)).toBeGreaterThanOrEqual(4.5)
  expect(contrast(theme.text.feedback.info.base, theme.background.raised.base)).toBeGreaterThanOrEqual(4.5)
})

test("lists exactly the two built-ins plus discovered user themes", () => {
  expect(Object.keys(allThemes()).toSorted()).toEqual(["brightened", "darkened", "supercode-dark", "supercode-light"])

  setCustomThemes({ mine: v1Themes.dracula })
  expect(Object.keys(allThemes()).toSorted()).toEqual(["brightened", "darkened", "mine", "supercode-dark", "supercode-light"])
})

test("a user theme named supercode-dark overrides the built-in", () => {
  setCustomThemes({ "supercode-dark": supercodeV2 })

  expect(allThemes()["supercode-dark"]).toBe(supercodeV2)
  expect(allThemes()["supercode-light"]).toBe(builtinTheme("supercode-light"))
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

function hex(color: RGBA) {
  return `#${color
    .toInts()
    .slice(0, 3)
    .map((x) => x.toString(16).padStart(2, "0"))
    .join("")}`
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

test.each([
  ["darkened", "dark"],
  ["brightened", "light"],
] as const)("%s ships as a built-in %s theme with a full palette", (name, mode) => {
  const doc = builtinTheme(name)
  expect(themeModes(doc)).toEqual([mode])
  const theme = resolveThemeDocument(doc, mode)
  const leaves = colors({ text: theme.text, background: theme.background, syntax: theme.syntax, diff: theme.diff })
  expect(leaves.length).toBeGreaterThan(40)
  leaves.forEach((val) => expect(val).toBeInstanceOf(RGBA))
})
