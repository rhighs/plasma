import { describe, expect, test } from "bun:test"
import { accentPresets, dark, diffAlternates, light, projectColors, type Palette } from "../src/theme/palettes.js"
import { accentText, projectColor, resolve } from "../src/theme/resolve.js"

/** A solid hex, or one of the reference's ink mixes, which stay `rgba` on purpose. */
const colour = /^(#[0-9a-f]{6}|rgba\(\d{1,3}, \d{1,3}, \d{1,3}, \d+(?:\.\d+)?\))$/i

/**
 * Every group whose leaves are colours. `glass` is left out because it also
 * carries numbers; its background is checked with the rest of it below.
 */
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
  "mode",
  "diff",
  "project",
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
  return leaves(value)
    .map(([path]) => path)
    .sort()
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
    return channels(front).map((value, index) => value * share + behind[index] * (1 - share)) as [
      number,
      number,
      number,
    ]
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
          (path.startsWith("space.") ||
            path.startsWith("radius.") ||
            path.startsWith("type.size.") ||
            path === "glass.blur") &&
          !(typeof value === "number" && value > 0),
      )
      expect(notSizes).toEqual([])

      // The glass tint is a colour, and its two settings are the reference's
      // own range: a share below 1 and a radius inside 1-64.
      expect(colour.test(theme.glass.background)).toBe(true)
      expect(theme.glass.opacity).toBeGreaterThan(0)
      expect(theme.glass.opacity).toBeLessThanOrEqual(1)
      expect(theme.glass.blur).toBeGreaterThanOrEqual(1)
      expect(theme.glass.blur).toBeLessThanOrEqual(64)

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
        ...Object.keys(palette.mode),
        ...Object.keys(palette.diff.added),
        ...Object.keys(palette.diff.removed),
        ...Object.keys(palette.glass),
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

    // A raised surface is the base step of the selection ladder: content 10%
    // over the canvas when dark, 6% when light, which is what the reference
    // paints a lifted card with.
    expect(dark.background.raised).toBe("#2c2c2c")
    expect(light.background.raised).toBe("#ebebeb")
  })

  test("the scales keep the reference's steps", () => {
    const theme = resolve("dark")
    // The 4-point rhythm, plus the 2-point micro step and the three half steps
    // the reference's own grid still reaches.
    expect(theme.space).toEqual({
      xxs: 2,
      xs: 4,
      xsMid: 6,
      sm: 8,
      smMid: 10,
      md: 12,
      lg: 16,
      lgMid: 20,
      xl: 24,
      xxl: 32,
      xxxl: 48,
    })
    // Every radius the reference reaches for: 4 for a small chip, 6 for the
    // default control, 8 for a card, 10 for the queued-message card and the
    // /btw frame, 12 for a bubble and a popover, 16 for a floating card, and a
    // pill for anything round.
    expect(Object.values(theme.radius).sort((a, b) => a - b)).toEqual([4, 6, 8, 10, 12, 16, 9999])
    // The type scale runs from the smallest chip the client will draw to a
    // markdown h1, with the reference's own leadings under it.
    expect(theme.type.size).toEqual({
      micro: 10,
      xs: 11,
      sm: 12,
      md: 13,
      lg: 14,
      xl: 16,
      heading: 18,
      title: 22,
      emoji: 60,
    })
    expect(theme.type.lineHeight.label).toBe(1.4)
    expect(theme.type.lineHeight.prose * theme.type.size.lg).toBeCloseTo(24, 0)
    expect(theme.type.lineHeight.normal * theme.type.size.md).toBeCloseTo(20, 0)
  })

  test("the status vocabulary carries a failed tone as well as a refusal", () => {
    // Every state a row can be in has a role in the status family, so a screen
    // never borrows one from feedback to say what happened. The failure tone is
    // the reference's own red; the refusal stays a step quieter, because one of
    // them is an alert and the other is a standing state.
    for (const theme of [resolve("light"), resolve("dark")]) {
      const tones = Object.entries(theme.status)
      for (const [name, value] of tones) {
        expect(typeof value).toBe("string")
        expect(value.length).toBeGreaterThan(0)
        expect(tones.filter(([, other]) => other === value).length, `${name} shares a tone`).toBe(1)
      }
      expect(theme.status.failed).not.toBe(theme.status.refused)
    }
    expect(resolve("dark", { overrides: { status: { failed: "#123456" } } }).status.failed).toBe("#123456")
  })

  test("the mode pills carry the reference's own hues", () => {
    // The reference paints each leading mode with its own colour so two modes
    // are legible as two different things; the fills are ink mixes, because a
    // pill lands on the composer's surface rather than on the canvas.
    for (const scheme of ["light", "dark"] as const) {
      const theme = resolve(scheme)
      const tones = Object.values(theme.mode)
      expect(tones.length).toBe(4)
      for (const tone of tones) {
        expect(colour.test(tone.text)).toBe(true)
        expect(colour.test(tone.background)).toBe(true)
      }
      const hues = tones.map((tone) => tone.text)
      expect(new Set(hues).size).toBe(hues.length)
      expect(theme.mode.plan.text).not.toBe(resolve(scheme === "light" ? "dark" : "light").mode.plan.text)
    }
    // A partial custom theme moves one role and leaves the rest of the group.
    const base = resolve("dark")
    const custom = resolve("dark", { overrides: { mode: { plan: { text: "#123456" } } } })
    expect(custom.mode.plan.text).toBe("#123456")
    expect(custom.mode.plan.background).toBe(base.mode.plan.background)
    expect(custom.mode.operator).toEqual(base.mode.operator)
  })

  test("the project palette is the reference's, and the hash only hands out its hues", () => {
    const theme = resolve("dark")
    expect(theme.project.palette).toEqual(projectColors)
    expect(theme.project.palette.length).toBe(9)
    for (const entry of theme.project.palette) expect(colour.test(entry)).toBe(true)

    // Index 0 means "no project"; the hash skips it, so a project with a path
    // always gets a colour that reads as a hue, and the same path always gets
    // the same one.
    const paths = ["/Users/ana/code/supercode", "/srv/apps/api", "C:\\work\\site", "notes", "a", ""]
    for (const path of paths) {
      const painted = projectColor(path)
      expect(theme.project.palette).toContain(painted)
      expect(painted).not.toBe(theme.project.palette[0])
      expect(projectColor(path)).toBe(painted)
    }
    expect(new Set(paths.map(projectColor)).size).toBeGreaterThan(1)

    // The palette is the same in both schemes — a project keeps its colour when
    // the page flips — and a caller can replace it.
    expect(resolve("light").project.palette).toEqual(theme.project.palette)
    expect(resolve("dark", { overrides: { project: { palette: ["#111111"] } } }).project.palette).toEqual(["#111111"])
  })

  test("the glass tint is the reference's, and stays resolvable without a host that can blur", () => {
    // Both clients paint this opaque; the role is the tint the reference's own
    // blend produces, plus the settings a native host takes when it can
    // composite a blur.
    expect(resolve("dark").glass).toEqual({ background: "#151515", opacity: 0.85, blur: 24 })
    expect(resolve("light").glass.background).toBe("#f7f7f7")
    expect(resolve("light", { overrides: { glass: { blur: 40 } } })).toMatchObject({
      glass: { blur: 40, opacity: 0.85 },
    })
    expect(resolve("dark", { overrides: { glass: { background: "#222222" } } }).glass.background).toBe("#222222")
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
        mode: { draft: { background: "#000000" } },
        glass: { blur: 40 },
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
    // The groups with no override at all resolve to the scheme's own values.
    expect(custom.mode.plan).toEqual(base.mode.plan)
    expect(custom.mode.draft.background).toBe("#000000")
    expect(custom.mode.draft.text).toBe(base.mode.draft.text)
    expect(custom.project.palette).toEqual(base.project.palette)
    expect(custom.glass.blur).toBe(40)
    expect(custom.glass.opacity).toBe(base.glass.opacity)

    // Nothing a custom theme left out resolves to `undefined`.
    expect(undefinedPaths(custom)).toEqual([])

    // An override that sets nothing changes nothing, and the base palette is
    // never mutated by a custom resolution.
    expect(resolve("light", { overrides: {} })).toEqual(resolve("light"))
    expect(resolve("light", { overrides: { text: { primary: "#123456" } } }).text.secondary).toBe(light.text.secondary)
    expect(light.text.primary).toBe("#2e2e2e")
  })

  test("a user accent owns the reader's own message", () => {
    // The reference's bubble is content at 10% in both schemes, and a quarter
    // of the reader's accent once they have chosen one, so their words read as
    // theirs. The neutral is the palette's; a chosen accent is the mix.
    expect(dark.background.bubble).toBe("#2c2c2c")
    expect(light.background.bubble).toBe("#e3e3e3")
    expect(resolve("dark").background.bubble).toBe(dark.background.bubble)
    expect(resolve("light").background.bubble).toBe(light.background.bubble)

    // #ec4899 at 24% over #171717 is (74, 35, 54); over #f7f7f7 it is
    // (244, 205, 224).
    expect(resolve("dark", { accent: "#ec4899" }).background.bubble).toBe("#4a2336")
    expect(resolve("light", { accent: "#ec4899" }).background.bubble).toBe("#f4cde0")

    // The palette's own accent is not a chosen one, and neither is a value
    // that is not a hex: both keep the neutral the palette paints.
    expect(resolve("dark", { accent: "#459bf7" }).background.bubble).toBe(dark.background.bubble)
    expect(resolve("light", { accent: "tomato" }).background.bubble).toBe(light.background.bubble)

    // A custom theme moves the neutral like any other background role.
    expect(resolve("dark", { overrides: { background: { bubble: "#123456" } } }).background.bubble).toBe("#123456")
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
