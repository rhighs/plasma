export * as Resolve from "./resolve.js"

import { dark, light, type Palette } from "./palettes.js"
import type { RadiusTokens, Scheme, SpaceTokens, Theme, TypeTokens } from "./tokens.js"

/**
 * Turns a scheme into the concrete token set a component reads.
 *
 * The scales below are scheme-independent on purpose: a phone and a desktop
 * differ in density, not in what 8 points of padding mean. Density becomes a
 * `Theme` variant the day we need one; inventing it now would give every screen
 * two ways to spell the same value.
 */
const space: SpaceTokens = { xs: 4, sm: 8, md: 12, lg: 16, xl: 24, xxl: 32 }

const radius: RadiusTokens = { sm: 6, md: 10, lg: 14, pill: 999 }

const type: TypeTokens = {
  size: { xs: 11, sm: 13, md: 15, lg: 18, xl: 22 },
  weight: { regular: "400", medium: "500", semibold: "600" },
  lineHeight: { tight: 1.25, normal: 1.45 },
}

export function resolve(scheme: Scheme): Theme {
  const palette: Palette = scheme === "dark" ? dark : light
  return {
    scheme,
    text: palette.text,
    background: palette.background,
    border: palette.border,
    action: palette.action,
    feedback: palette.feedback,
    space,
    radius,
    type,
  }
}
