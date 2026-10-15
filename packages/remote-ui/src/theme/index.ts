/**
 * The shared visual language for the remote clients: semantic tokens resolved
 * per scheme, and the provider that hands them to a component tree.
 */
export { Provider, useTheme } from "./context.js"
export { resolve } from "./resolve.js"
export { dark, light } from "./palettes.js"
export type { Palette } from "./palettes.js"
export type {
  ActionTokens,
  BackgroundTokens,
  BorderTokens,
  FeedbackState,
  FeedbackTokens,
  RadiusTokens,
  Scheme,
  SpaceTokens,
  TextTokens,
  Theme,
  TypeTokens,
} from "./tokens.js"
