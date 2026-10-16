export * as Resolve from "./resolve.js"

import { dark, diffAlternates, light, type Palette } from "./palettes.js"
import type {
  AccentTokens,
  DiffPaletteName,
  DiffTokens,
  ElevationTokens,
  RadiusTokens,
  Scheme,
  ShadowTokens,
  SpaceTokens,
  Theme,
  ThemeOverride,
  TypeTokens,
} from "./tokens.js"

/**
 * Turns a scheme into the concrete token set a component reads.
 *
 * The scales below are scheme-independent on purpose: a phone and a desktop
 * differ in density, not in what 8 points of padding mean. Density becomes a
 * `Theme` variant the day we need one; inventing it now would give every screen
 * two ways to spell the same value.
 *
 * The values are MonoCode's (MIT; see the repository NOTICE): a 4-point rhythm
 * with a 2-point micro step, the seven radii up to a 16-point floating card, and
 * the nine sizes the reference uses between a diff line number and a markdown h1.
 * The reference's 10px `micro` is a desktop measure — a screen at thumb density
 * steps up to `xs`.
 */
const space: SpaceTokens = { xxs: 2, xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32, xxxl: 48 }

const radius: RadiusTokens = { xs: 4, sm: 6, md: 8, lg: 10, xl: 12, xxl: 16, pill: 9999 }

const type: TypeTokens = {
  size: { micro: 10, xs: 11, sm: 12, md: 13, lg: 14, xl: 16, heading: 18, title: 22, emoji: 60 },
  weight: { regular: "400", medium: "500", semibold: "600", bold: "700" },
  lineHeight: { label: 1.4, tight: 1.35, normal: 1.55 },
}

/** Nothing is drawn: the default, and the value a screen resets an elevation to. */
const flatShadow: ShadowTokens = { color: "#000000", opacity: 0, offset: { x: 0, y: 0 }, radius: 0, elevation: 0 }

/**
 * Depth per scheme. The reference is flat — hairlines carry the structure and
 * only what leaves the page carries a shadow — so the ladder is short. Dark
 * lifts with black; the light theme tints the same shadows with its content
 * colour, which is what keeps a floating card readable on a light page.
 */
const elevation: Record<Scheme, ElevationTokens> = {
  light: {
    flat: flatShadow,
    raised: { color: "#2e2e2e", opacity: 0.06, offset: { x: 0, y: 2 }, radius: 6, elevation: 1 },
    floating: { color: "#2e2e2e", opacity: 0.09, offset: { x: 0, y: 6 }, radius: 24, elevation: 3 },
  },
  dark: {
    flat: flatShadow,
    raised: { color: "#000000", opacity: 0.18, offset: { x: 0, y: 4 }, radius: 12, elevation: 3 },
    floating: { color: "#000000", opacity: 0.1, offset: { x: 0, y: 20 }, radius: 25, elevation: 8 },
  },
}

export interface ResolveOptions {
  /**
   * A user-chosen accent from appearance settings. Its foreground and pressed
   * values are derived from it the way the reference derives them; `null` or
   * absent keeps the scheme's own accent.
   */
  readonly accent?: string | null
  /** Which diff palette to resolve. Absent keeps the reference's own pair. */
  readonly diff?: DiffPaletteName
  /** A partial custom theme. Anything left out falls back to the scheme's palette. */
  readonly overrides?: ThemeOverride
}

export function resolve(scheme: Scheme, options: ResolveOptions = {}): Theme {
  const palette = scheme === "dark" ? dark : light
  const theme: Theme = {
    scheme,
    text: palette.text,
    background: palette.background,
    border: palette.border,
    selection: palette.selection,
    action: palette.action,
    accent: options.accent == null ? palette.accent : accentTokens(options.accent, palette),
    formfield: palette.formfield,
    feedback: palette.feedback,
    status: palette.status,
    diff: diffTokens(options.diff, scheme, palette),
    elevation: elevation[scheme],
    space,
    radius,
    type,
  }
  return apply(theme, options.overrides)
}

/**
 * The reference's rule for text on an accent: black on a bright accent, white on
 * a dark one, by relative luminance. A value that is not a six-digit hex keeps
 * the default accent's foreground rather than guessing at one.
 */
export function accentText(color: string): "#000000" | "#ffffff" {
  const channels = parseHex(color)
  if (channels === null) return "#000000"
  const luminance =
    0.2126 * channelLuminance(channels[0]) +
    0.7152 * channelLuminance(channels[1]) +
    0.0722 * channelLuminance(channels[2])
  return luminance > 0.179 ? "#000000" : "#ffffff"
}

/** The three accent roles for a user-chosen colour. */
function accentTokens(color: string, palette: Palette): AccentTokens {
  return {
    color,
    text: accentText(color),
    // Pressed mixes the accent towards the content colour — `background.inverse`
    // holds that ink in both schemes — so a dark accent and a bright one both
    // move in the direction of the page.
    pressed: mix(color, palette.background.inverse, 0.88),
  }
}

/** The chosen diff palette for this scheme; "default" is the palette's own pair. */
function diffTokens(name: DiffPaletteName | undefined, scheme: Scheme, palette: Palette): DiffTokens {
  if (name === undefined || name === "default") return palette.diff
  return diffAlternates[name][scheme]
}

/**
 * Applies a partial custom theme. Every group merges over its resolved
 * counterpart and a key the custom theme left out — or set to `undefined` —
 * keeps the scheme's value, so no role can be blanked into `undefined`.
 */
function apply(theme: Theme, overrides: ThemeOverride | undefined): Theme {
  if (overrides === undefined) return theme
  return {
    scheme: theme.scheme,
    text: merge(theme.text, overrides.text),
    background: merge(theme.background, overrides.background),
    border: merge(theme.border, overrides.border),
    selection: merge(theme.selection, overrides.selection),
    action: merge(theme.action, overrides.action),
    accent: merge(theme.accent, overrides.accent),
    formfield: merge(theme.formfield, overrides.formfield),
    feedback: {
      info: merge(theme.feedback.info, overrides.feedback?.info),
      success: merge(theme.feedback.success, overrides.feedback?.success),
      warning: merge(theme.feedback.warning, overrides.feedback?.warning),
      danger: merge(theme.feedback.danger, overrides.feedback?.danger),
    },
    status: merge(theme.status, overrides.status),
    diff: {
      added: merge(theme.diff.added, overrides.diff?.added),
      removed: merge(theme.diff.removed, overrides.diff?.removed),
    },
    elevation: {
      flat: merge(theme.elevation.flat, overrides.elevation?.flat),
      raised: merge(theme.elevation.raised, overrides.elevation?.raised),
      floating: merge(theme.elevation.floating, overrides.elevation?.floating),
    },
    space: merge(theme.space, overrides.space),
    radius: merge(theme.radius, overrides.radius),
    type: {
      size: merge(theme.type.size, overrides.type?.size),
      weight: merge(theme.type.weight, overrides.type?.weight),
      lineHeight: merge(theme.type.lineHeight, overrides.type?.lineHeight),
    },
  }
}

/** One group of a custom theme over its resolved base. */
function merge<T extends object>(base: T, override: Partial<T> | undefined): T {
  if (override === undefined) return base
  const set = Object.entries(override).filter(([, value]) => value !== undefined)
  if (set.length === 0) return base
  return Object.assign({}, base, Object.fromEntries(set)) as T
}

/** Splits `#rrggbb` into its three channels, or `null` when the value is not one. */
function parseHex(color: string): [number, number, number] | null {
  const hex = /^#([0-9a-f]{6})$/i.exec(color)?.[1]
  if (hex === undefined) return null
  const value = Number.parseInt(hex, 16)
  return [(value >> 16) & 0xff, (value >> 8) & 0xff, value & 0xff]
}

/** The sRGB → linear step of WCAG relative luminance. */
function channelLuminance(channel: number): number {
  const value = channel / 255
  return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
}

/** Blends `color` over `over`, at `weight` of the first colour. */
function mix(color: string, over: string, weight: number): string {
  const from = parseHex(color)
  const to = parseHex(over)
  if (from === null || to === null) return color
  const channels = from.map((value, index) => Math.round(value * weight + to[index] * (1 - weight)))
  return `#${channels.map((value) => value.toString(16).padStart(2, "0")).join("")}`
}
