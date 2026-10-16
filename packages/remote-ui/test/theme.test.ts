import { describe, expect, test } from "bun:test"
import { accentPresets, dark, diffAlternates, light, type Palette } from "../src/theme/palettes.js"
import { accentText, resolve } from "../src/theme/resolve.js"

/** A solid hex, or one of the reference's ink mixes, which stay `rgba` on purpose. */
const colour = /^(#[0-9a-f]{6}|rgba\(\d{1,3}, \d{1,3}, \d{1,3}, \d+(?:\.\d+)?\))$/i

const colourGroups = [
  "text",
  "background",
  "border",
  "selection",
  "action",
  "accent",
  "formfield",
  "feedback",
  "status",
  "diff",
]

/** Every leaf of a resolved theme, keyed by path, so a new group is covered without editing the test. */
function leaves(value: object, path = ""): Array<[string, string | number]> {
  return Object.entries(value).flatMap(([key, entry]) => {
    const at = path === "" ? key : `${path}.${key}`
    if (typeof entry === "object" && entry !== null) return leaves(entry, at)
    return typeof entry === "string" || typeof entry === "number" ? [[at, entry] as [string, string | number]] : []
  })
}

function paths(value: object): string[] {
  return leaves(value).map(([path]) => path).sort()
}

/** Paths whose value is `undefined`: what an unguarded merge would leave in a custom theme. */
function undefinedPaths(value: object, path = ""): string[] {
  return Object.entries(value).flatMap(([key, entry]) => {
    const at = path === "" ? key : `${path}.${key}`
    if (entry === undefined) return [at]
    if (typeof entry === "object" && entry !== null) return undefinedPaths(entry, at)
    return []
  })
}

function channels(value: string): [number, number, number] {
  const hex = /^#([0-9a-f]{6})$/i.exec(value)?.[1]
  if (hex !== undefined) {
    const int = Number.parseInt(hex, 16)
    return [(int >> 16) & 0xff, (int >> 8) & 0xff, int & 0xff]
  }
  const rgba = /^rgba\((\d{1,3}), (\d{1,3}), (\d{1,3}), [\d.]+\)$/.exec(value)
  if (rgba === null) throw new Error(`not a colour: ${value}`)
  return [Number(rgba[1]), Number(rgba[2]), Number(rgba[3])]
}

function alpha(value: string): number {
  const rgba = /^rgba\(\d{1,3}, \d{1,3}, \d{1,3}, ([\d.]+)\)$/.exec(value)
  return rgba === null ? 1 : Number(rgba[1])
}

function luminance(rgb: [number, number, number]): number {
  const [r, g, b] = rgb.map((channel) => {
    const value = channel / 255
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/** Foreground over background over the canvas: the stack a screen really paints. */
function contrast(foreground: string, background: string, canvas: string): number {
  const paint = (front: string, behind: [number, number, number]) => {
    const share = alpha(front)
    return channels(front).map((value, index) => value * share + behind[index] * (1 - share)) as [number, number, number]
  }
  const surface = paint(background, channels(canvas))
  const [lighter, darker] = [luminance(paint(foreground, surface)), luminance(surface)].sort((a, b) => b - a)
  return (lighter + 0.05) / (darker + 0.05)
}

describe("the theme", () => {
  test("resolves every role in both schemes", () => {
    for (const scheme of ["light", "dark"] as const) {
      const theme = resolve(scheme)
      expect(theme.scheme).toBe(scheme)

      // A role cannot resolve to nothing, whichever group it lives in.
      const blank = leaves(theme).filter(([, value]) => typeof value === "string" && value.length === 0)
      expect(blank).toEqual([])
      expect(undefinedPaths(theme)).toEqual([])

      // Every colour role is a colour, in either the solid or the ink-mix form.
      const notColours = leaves(theme)
        .filter(([path]) => colourGroups.some((group) => path.startsWith(`${group}.`)))
        .filter(([, value]) => !colour.test(String(value)))
      expect(notColours).toEqual([])

      const notSizes = leaves(theme).filter(
        ([path, value]) =>
          (path.startsWith("space.") || path.startsWith("radius.") || path.startsWith("type.size.")) &&
          !(typeof value === "number" && value > 0),
      )
      expect(notSizes).toEqual([])

      // The unresolved elevation levels are real shadows, and `flat` really is flat.
      expect(theme.elevation.flat.opacity).toBe(0)
      expect(theme.elevation.flat.radius).toBe(0)
      expect(theme.elevation.raised.radius).toBeGreaterThan(0)
      expect(theme.elevation.floating.offset.y).toBeGreaterThan(theme.elevation.raised.offset.y)
    }
  })

  test("the two schemes are actually different, role for role", () => {
    const lightTheme = resolve("light")
    const darkTheme = resolve("dark")
    expect(lightTheme.text.primary).not.toBe(darkTheme.text.primary)
    expect(lightTheme.background.canvas).not.toBe(darkTheme.background.canvas)

    // Both palettes carry the same role names, so a component cannot work in
    // one scheme and silently fall back in the other.
    const roles = (palette: Palette) =>
      [
        ...Object.keys(palette.text),
        ...Object.keys(palette.background),
        ...Object.keys(palette.border),
        ...Object.keys(palette.selection),
        ...Object.keys(palette.action),
        ...Object.keys(palette.accent),
        ...Object.keys(palette.formfield),
        ...Object.keys(palette.feedback),
        ...Object.keys(palette.status),
        ...Object.keys(palette.diff.added),
        ...Object.keys(palette.diff.removed),
      ].sort()
    expect(roles(light)).toEqual(roles(dark))

    // And the two resolutions expose the same group shape, including the scales
    // and the elevation the palettes do not carry themselves.
    expect(paths(lightTheme)).toEqual(paths(darkTheme))
  })

  test("the palettes keep the reference's seeds", () => {
    // MonoCode derives every neutral from one background and one content colour.
    expect(dark.background.canvas).toBe("#171717")
    expect(dark.text.primary).toBe("#ebebeb")
    expect(dark.background.surface).toBe(dark.background.canvas)
    expect(light.background.canvas).toBe("#f7f7f7")
    expect(light.text.primary).toBe("#2e2e2e")
    expect(light.background.surface).toBe(light.background.canvas)
  })

  test("the status vocabulary carries a refusal the alert colour cannot be mistaken for", () => {
    // A machine or session paints its dot and label from the status family, so
    // every state one can be in needs a role there — including "present but
    // refused". It is a standing state, so it must be distinguishable from the
    // alert that `feedback.danger` fires when something has just gone wrong.
    for (const palette of [light, dark]) {
      expect(palette.status.refused).not.toBe(palette.feedback.danger.text)
      expect(palette.status.refused).not.toBe(palette.status.idle)
    }
    // And a custom theme can move it like any other status role.
    expect(resolve("dark", { overrides: { status: { refused: "#123456" } } }).status.refused).toBe("#123456")
  })

  test("body text and every feedback pair clear WCAG AA", () => {
    const failing: string[] = []
    for (const scheme of ["light", "dark"] as const) {
      const theme = resolve(scheme)
      const canvas = theme.background.canvas
      for (const surface of [theme.background.canvas, theme.background.surface]) {
        for (const [role, colour] of [
          ["primary", theme.text.primary],
          ["secondary", theme.text.secondary],
        ] as const) {
          const ratio = contrast(colour, surface, canvas)
          if (ratio < 4.5) failing.push(`${scheme} text.${role} on ${surface} is ${ratio.toFixed(2)}:1`)
        }
      }
      for (const [state, colours] of Object.entries(theme.feedback)) {
        const ratio = contrast(colours.text, colours.background, canvas)
        if (ratio < 4.5) failing.push(`${scheme} feedback.${state} is ${ratio.toFixed(2)}:1`)
      }
    }
    expect(failing).toEqual([])
  })

  test("a partial custom theme falls back instead of resolving to undefined", () => {
    const base = resolve("dark")
    const custom = resolve("dark", {
      overrides: {
        text: { primary: "#ff0000", secondary: undefined },
        background: {},
        feedback: { warning: { text: "#00ff00" } },
        type: { size: { title: 30 } },
      },
    })

    expect(custom.text.primary).toBe("#ff0000")
    // A group the override only partly fills keeps every other role.
    expect(custom.text.secondary).toBe(base.text.secondary)
    expect(custom.text.muted).toBe(base.text.muted)
    expect(custom.background.surface).toBe(base.background.surface)
    expect(custom.feedback.warning.text).toBe("#00ff00")
    expect(custom.feedback.warning.background).toBe(base.feedback.warning.background)
    expect(custom.feedback.danger).toEqual(base.feedback.danger)
    expect(custom.type.size.title).toBe(30)
    expect(custom.type.size.emoji).toBe(base.type.size.emoji)

    // Nothing a custom theme left out resolves to `undefined`.
    expect(undefinedPaths(custom)).toEqual([])

    // An override that sets nothing changes nothing, and the base palette is
    // never mutated by a custom resolution.
    expect(resolve("light", { overrides: {} })).toEqual(resolve("light"))
    expect(resolve("light", { overrides: { text: { primary: "#123456" } } }).text.secondary).toBe(light.text.secondary)
    expect(light.text.primary).toBe("#2e2e2e")
  })

  test("a user accent derives its foreground and pressed value", () => {
    // The default accent resolves to the palette's own three roles, because the
    // derivation and the stored values are the same recipe.
    expect(resolve("dark", { accent: "#459bf7" }).accent).toEqual(dark.accent)
    expect(resolve("light", { accent: "#459bf7" }).accent).toEqual(light.accent)

    expect(accentText("#f59e0b")).toBe("#000000")
    expect(accentText("#1e1b4b")).toBe("#ffffff")
    // A value that is not a hex keeps the default accent's foreground.
    expect(accentText("tomato")).toBe("#000000")

    for (const preset of accentPresets) expect(preset).toMatch(/^#[0-9a-f]{6}$/)
    const pink = resolve("dark", { accent: "#ec4899" })
    expect(pink.accent.color).toBe("#ec4899")
    expect(pink.accent.text).toBe("#000000")
    expect(pink.accent.pressed).not.toBe(pink.accent.color)

    // A custom accent leaves every other role alone.
    expect(pink.text).toEqual(dark.text)
  })

  test("every diff palette resolves in both schemes", () => {
    for (const scheme of ["light", "dark"] as const) {
      const base = resolve(scheme)
      expect(resolve(scheme, { diff: "default" }).diff).toEqual(base.diff)

      for (const name of ["colorblind", "highContrast"] as const) {
        const alternate = resolve(scheme, { diff: name })
        expect(alternate.diff).toEqual(diffAlternates[name][scheme])
        expect(alternate.diff.added.marker).not.toBe(base.diff.added.marker)
        expect(alternate.diff.removed.marker).not.toBe(base.diff.removed.marker)
        expect(paths(alternate)).toEqual(paths(base))
      }
    }
  })
})
