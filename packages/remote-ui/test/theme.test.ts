import { describe, expect, test } from "bun:test"
import { dark, light, type Palette } from "../src/theme/palettes.js"
import { resolve } from "../src/theme/resolve.js"

const colour = /^#[0-9a-f]{6}$/i

describe("the theme", () => {
  test("resolves every role in both schemes", () => {
    for (const scheme of ["light", "dark"] as const) {
      const theme = resolve(scheme)
      expect(theme.scheme).toBe(scheme)

      for (const value of Object.values(theme.text)) expect(value).toMatch(colour)
      for (const value of Object.values(theme.background)) expect(value).toMatch(colour)
      for (const value of Object.values(theme.border)) expect(value).toMatch(colour)
      for (const value of Object.values(theme.action)) expect(value).toMatch(colour)
      for (const state of Object.values(theme.feedback)) {
        expect(Object.keys(state).sort()).toEqual(["background", "border", "text"])
        for (const value of Object.values(state)) expect(value).toMatch(colour)
      }

      for (const value of Object.values(theme.space)) expect(value).toBeGreaterThan(0)
      for (const value of Object.values(theme.radius)) expect(value).toBeGreaterThan(0)
      for (const value of Object.values(theme.type.size)) expect(value).toBeGreaterThan(0)
    }
  })

  test("the two schemes are actually different, role for role", () => {
    const lightTheme = resolve("light")
    const darkTheme = resolve("dark")
    expect(lightTheme.text.primary).not.toBe(darkTheme.text.primary)
    expect(lightTheme.background.canvas).not.toBe(darkTheme.background.canvas)

    // Both palettes carry the same role names, so a component cannot work in
    // one scheme and silently fall back in the other.
    const roles = (palette: Palette) => [
      ...Object.keys(palette.text),
      ...Object.keys(palette.background),
      ...Object.keys(palette.border),
      ...Object.keys(palette.action),
      ...Object.keys(palette.feedback),
    ].sort()
    expect(roles(light)).toEqual(roles(dark))
  })
})
