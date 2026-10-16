/**
 * The shared visual language for the remote clients: semantic tokens resolved
 * per scheme, and the provider that hands them to a component tree.
 */
export { Provider, useTheme } from "./context.js"
export { accentText, projectColor, resolve } from "./resolve.js"
export type { ResolveOptions } from "./resolve.js"
export { accentPresets, dark, diffAlternates, light, projectColors } from "./palettes.js"
export type { Palette } from "./palettes.js"
export type {
  AccentTokens,
  ActionTokens,
  BackgroundTokens,
  BorderTokens,
  DiffPaletteName,
  DiffSideTokens,
  DiffTokens,
  ElevationTokens,
  FeedbackState,
  FeedbackTokens,
  FormFieldTokens,
  GlassTokens,
  ModeTone,
  ModeTokens,
  ProjectTokens,
  RadiusTokens,
  Scheme,
  SelectionTokens,
  ShadowTokens,
  SpaceTokens,
  StatusTokens,
  TextTokens,
  Theme,
  ThemeOverride,
  TypeTokens,
} from "./tokens.js"
