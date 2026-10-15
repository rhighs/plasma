export * as Palettes from "./palettes.js"

import type { FeedbackTokens, Theme } from "./tokens.js"

/**
 * Two palettes, one per scheme. They carry no semantics of their own — the role
 * each value plays is assigned in `resolve.ts`, so a value can be swapped for a
 * different scheme without touching a screen.
 *
 * Contrast is aimed at WCAG AA for body text: `text.primary` and
 * `text.secondary` on `background.canvas` and `background.surface`, and the
 * feedback pairs, are all at or above 4.5:1.
 */
export interface Palette {
  readonly text: Theme["text"]
  readonly background: Theme["background"]
  readonly border: Theme["border"]
  readonly action: Theme["action"]
  readonly feedback: FeedbackTokens
}

export const light: Palette = {
  text: {
    primary: "#14171a",
    secondary: "#49525a",
    muted: "#6f787f",
    inverse: "#ffffff",
    link: "#0b57d0",
  },
  background: {
    canvas: "#f5f6f7",
    surface: "#ffffff",
    raised: "#ffffff",
    inset: "#eceff0",
    inverse: "#14171a",
  },
  border: {
    subtle: "#e5e8e9",
    default: "#d3d8d8",
    strong: "#a7b0ae",
    focus: "#0b57d0",
  },
  action: {
    primary: "#0b57d0",
    primaryText: "#ffffff",
    primaryPressed: "#0947ab",
    secondary: "#eceff0",
    secondaryText: "#14171a",
    disabled: "#e5e8e9",
    disabledText: "#8d979c",
  },
  feedback: {
    info: { text: "#0b4aa8", background: "#e8f0fe", border: "#c2d5f7" },
    success: { text: "#14603a", background: "#e6f4ea", border: "#bce2c8" },
    warning: { text: "#7a4f00", background: "#fdf3e0", border: "#eed9b0" },
    danger: { text: "#a02318", background: "#fcebe9", border: "#f2c7c3" },
  },
}

export const dark: Palette = {
  text: {
    primary: "#e8ecec",
    secondary: "#a9b3b6",
    muted: "#828d90",
    inverse: "#101314",
    link: "#7cb2ff",
  },
  background: {
    canvas: "#0f1213",
    surface: "#171b1c",
    raised: "#1e2325",
    inset: "#0b0e0f",
    inverse: "#e8ecec",
  },
  border: {
    subtle: "#242a2c",
    default: "#333b3e",
    strong: "#4c585c",
    focus: "#7cb2ff",
  },
  action: {
    primary: "#3b82f6",
    primaryText: "#ffffff",
    primaryPressed: "#2f6fd6",
    secondary: "#242a2c",
    secondaryText: "#e8ecec",
    disabled: "#242a2c",
    disabledText: "#6d777b",
  },
  feedback: {
    info: { text: "#9cc2ff", background: "#152742", border: "#26456b" },
    success: { text: "#86d3a6", background: "#12291e", border: "#264d36" },
    warning: { text: "#e8c37a", background: "#2b2211", border: "#4b3c1c" },
    danger: { text: "#f0a8a2", background: "#2f1a19", border: "#5a2d2a" },
  },
}
