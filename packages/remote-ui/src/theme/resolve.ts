export * as Resolve from "./resolve.js"

import { dark, diffAlternates, light, projectColors, type Palette } from "./palettes.js"
import type {
  AccentTokens,
  BackgroundTokens,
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
 * Turns a scheme into the concrete token set a component reads. The scales are
 * scheme-independent. Values follow MonoCode (MIT, see the repository NOTICE).
 */
const space: SpaceTokens = {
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
}

const radius: RadiusTokens = { xs: 4, sm: 6, md: 8, lg: 10, xl: 12, xxl: 16, pill: 9999 }

const type: TypeTokens = {
  size: { micro: 10, xs: 11, sm: 12, md: 13, lg: 14, xl: 16, heading: 18, title: 22, emoji: 60 },
  weight: { regular: "400", medium: "500", semibold: "600", bold: "700" },
  lineHeight: { label: 1.4, normal: 1.55, prose: 1.71 },
}

/** Nothing is drawn: the default, and the value a screen resets an elevation to. */
const flatShadow: ShadowTokens = { color: "#000000", opacity: 0, offset: { x: 0, y: 0 }, radius: 0, elevation: 0 }

/** Depth per scheme. Dark shadows are black; light shadows use the content colour. */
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
  /** A user-chosen accent. Its foreground and pressed values are derived from it; `null` or absent keeps the scheme's accent. */
  readonly accent?: string | null
  /** Which diff palette to resolve. Absent keeps the default pair. */
  readonly diff?: DiffPaletteName
  /** A partial custom theme. Anything left out falls back to the scheme's palette. */
  readonly overrides?: ThemeOverride
}

export function resolve(scheme: Scheme, options: ResolveOptions = {}): Theme {
  const palette = scheme === "dark" ? dark : light
  const theme: Theme = {
    scheme,
    text: palette.text,
    background: backgroundTokens(options.accent, palette),
    border: palette.border,
    selection: palette.selection,
    action: palette.action,
    accent: options.accent == null ? palette.accent : accentTokens(options.accent, palette),
    formfield: palette.formfield,
    feedback: palette.feedback,
    status: palette.status,
    mode: palette.mode,
    diff: diffTokens(options.diff, scheme, palette),
    project: { palette: projectColors },
    elevation: elevation[scheme],
    glass: palette.glass,
    space,
    radius,
    type,
  }
  return apply(theme, options.overrides)
}

/**
 * Background roles for a scheme. The reader's own message takes the chosen accent
 * at 24% over the canvas. A value that is not a six-digit hex, or equals the
 * palette accent, keeps the palette's neutral.
 */
function backgroundTokens(accent: string | null | undefined, palette: Palette): BackgroundTokens {
  if (accent == null || accent.toLowerCase() === palette.accent.color || parseHex(accent) === null) {
    return palette.background
  }
  return { ...palette.background, bubble: mix(accent, palette.background.canvas, 0.24) }
}

/**
 * A project's colour: a hash of its path into the palette, skipping the neutral.
 * The same path always gets the same colour.
 */
export function projectColor(project: string): string {
  // Hashes UTF-16 code units, not code points, so paths with emoji hash differently.
  let hash = 0
  for (let index = 0; index < project.length; index++) hash = (hash * 31 + project.charCodeAt(index)) >>> 0
  return projectColors[(hash % (projectColors.length - 1)) + 1]
}

/** Black text on a bright accent, white on a dark one, by relative luminance. Non-hex values get black. */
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
    // Mixes toward `background.inverse`, so bright and dark accents both move toward the page.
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
    mode: {
      plan: merge(theme.mode.plan, overrides.mode?.plan),
      operator: merge(theme.mode.operator, overrides.mode?.operator),
      orchestrator: merge(theme.mode.orchestrator, overrides.mode?.orchestrator),
      draft: merge(theme.mode.draft, overrides.mode?.draft),
    },
    diff: {
      added: merge(theme.diff.added, overrides.diff?.added),
      removed: merge(theme.diff.removed, overrides.diff?.removed),
    },
    project: {
      palette: overrides.project?.palette ?? theme.project.palette,
    },
    elevation: {
      flat: merge(theme.elevation.flat, overrides.elevation?.flat),
      raised: merge(theme.elevation.raised, overrides.elevation?.raised),
      floating: merge(theme.elevation.floating, overrides.elevation?.floating),
    },
    glass: merge(theme.glass, overrides.glass),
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
  return Object.assign({}, base, Object.fromEntries(set))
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
