import { expect, test } from "bun:test"
import { generateSyntax, migrateV1, resolveThemeDocument } from "../src/tui/index.js"
import type { ThemeV1Json } from "../src/tui/v1.js"

const source: ThemeV1Json = await Bun.file(
  new URL("../../tui/test/fixture/themes/supercode-v1.json", import.meta.url),
).json()
const document = migrateV1(source)

test.each(["light", "dark"] as const)("resolves %s themes without status tokens", (mode) => {
  const theme = resolveThemeDocument(document, mode)
  expect("status" in theme.text).toBeFalse()
  expect(theme.hue.accent[800]).toBeDefined()
  expect(theme.hue.interactive[800]).toBeDefined()
})

test("registers every ultracode glow scope with distinct rainbow hues", () => {
  const resolved = (["light", "dark"] as const).map((mode) => {
    const syntax = generateSyntax(resolveThemeDocument(document, mode))
    return {
      mode,
      base: Array.from({ length: 7 }, (_, step) => syntax.getStyleId(`extmark.ultracode.${step}`)),
      shimmer: Array.from({ length: 7 }, (_, step) => syntax.getStyleId(`extmark.ultracode.shimmer.${step}`)),
    }
  })
  expect(
    resolved.map(({ mode, base, shimmer }) => [
      mode,
      [...base, ...shimmer].some((id) => id === null || id === undefined),
    ]),
  ).toEqual([
    ["light", false],
    ["dark", false],
  ])
  expect(resolved.map(({ mode, base }) => [mode, new Set(base).size > 1])).toEqual([
    ["light", true],
    ["dark", true],
  ])
})
