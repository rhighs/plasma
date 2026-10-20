export * as Palettes from "./palettes.js"

import type {
  AccentTokens,
  ActionTokens,
  BackgroundTokens,
  BorderTokens,
  DiffPaletteName,
  DiffTokens,
  FeedbackTokens,
  FormFieldTokens,
  GlassTokens,
  ModeTokens,
  Scheme,
  SelectionTokens,
  StatusTokens,
  TextTokens,
} from "./tokens.js"

/**
 * Two palettes, one per scheme. They carry no semantics; `resolve.ts` assigns
 * each value its role. Values follow MonoCode (MIT, see the repository NOTICE):
 * neutrals are mixed from one content colour over `background.canvas`, and roles
 * that layer over unknown surfaces stay `rgba()` of that ink.
 *
 * Body text and feedback pairs are at or above WCAG AA 4.5:1 contrast. The muted
 * steps are dim on purpose; they carry metadata, not prose.
 */
export interface Palette {
  readonly text: TextTokens
  readonly background: BackgroundTokens
  readonly border: BorderTokens
  readonly selection: SelectionTokens
  readonly action: ActionTokens
  readonly accent: AccentTokens
  readonly formfield: FormFieldTokens
  readonly feedback: FeedbackTokens
  readonly status: StatusTokens
  readonly mode: ModeTokens
  /** The default diff palette; the alternates below swap just these roles. */
  readonly diff: DiffTokens
  /** The window-chrome tint, painted opaque by both clients. */
  readonly glass: GlassTokens
}

export const light: Palette = {
  text: {
    primary: "#2e2e2e",
    secondary: "#6a6a6a",
    muted: "#939393",
    faint: "#b1b1b1",
    inverse: "#f7f7f7",
    link: "#0863c4",
    skill: "#a07c10",
    mention: "#0284c7",
    heading: "#be185d",
  },
  background: {
    canvas: "#f7f7f7",
    // MonoCode separates panels with a hairline rather than a fill, so a
    // surface and the canvas share a colour and structure comes from the border.
    surface: "#f7f7f7",
    raised: "#ebebeb",
    inset: "#f1f1f1",
    inverse: "#2e2e2e",
    bubble: "#e3e3e3",
  },
  border: {
    subtle: "rgba(46, 46, 46, 0.07)",
    default: "rgba(46, 46, 46, 0.10)",
    strong: "rgba(46, 46, 46, 0.20)",
    focus: "#459bf7",
  },
  selection: {
    subtle: "rgba(46, 46, 46, 0.05)",
    default: "rgba(46, 46, 46, 0.06)",
    strong: "rgba(46, 46, 46, 0.07)",
    hover: "rgba(46, 46, 46, 0.10)",
    emphasis: "rgba(46, 46, 46, 0.14)",
  },
  action: {
    primary: "#2e2e2e",
    primaryText: "#f7f7f7",
    primaryPressed: "rgba(46, 46, 46, 0.90)",
    secondary: "rgba(46, 46, 46, 0.10)",
    secondaryText: "rgba(46, 46, 46, 0.80)",
    disabled: "rgba(46, 46, 46, 0.08)",
    disabledText: "rgba(46, 46, 46, 0.35)",
  },
  accent: {
    color: "#459bf7",
    text: "#000000",
    pressed: "#428edf",
  },
  formfield: {
    text: "#4c4c4c",
    ordinal: "#7e7e7e",
    selected: "#459bf7",
  },
  feedback: {
    info: { text: "#1d4ed8", background: "rgba(29, 78, 216, 0.12)", border: "rgba(29, 78, 216, 0.28)" },
    success: { text: "#036e50", background: "rgba(4, 120, 87, 0.12)", border: "rgba(4, 120, 87, 0.28)" },
    warning: { text: "#92400e", background: "rgba(180, 83, 9, 0.12)", border: "rgba(180, 83, 9, 0.28)" },
    danger: { text: "#be123c", background: "rgba(190, 18, 60, 0.12)", border: "rgba(190, 18, 60, 0.28)" },
  },
  status: {
    needsInput: "#b45309",
    working: "#0863c4",
    done: "#047857",
    // Darker than the dark-scheme red, which has too little contrast on a light page.
    failed: "#be123c",
    draft: "#888888",
    idle: "#9d9d9d",
    // Deeper than `feedback.danger` (#be123c) rather than brighter: on a light
    // page a revoke is a standing state, and only the alert red should shout.
    refused: "#9f1239",
  },
  mode: {
    // Plan uses yellow-800 so its label clears the same contrast as its neighbours.
    plan: { text: "#854d0e", background: "rgba(253, 224, 71, 0.12)" },
    operator: { text: "#0369a1", background: "rgba(14, 165, 233, 0.15)" },
    orchestrator: { text: "#a21caf", background: "rgba(217, 70, 239, 0.15)" },
    draft: { text: "#6a6a6a", background: "rgba(46, 46, 46, 0.05)" },
  },
  diff: {
    added: {
      marker: "#10b981",
      text: "#047857",
      background: "rgba(16, 185, 129, 0.15)",
      gutter: "rgba(16, 185, 129, 0.25)",
    },
    removed: {
      marker: "#f43f5e",
      text: "#be123c",
      background: "rgba(244, 63, 94, 0.15)",
      gutter: "rgba(244, 63, 94, 0.25)",
    },
  },
  // Only the dark glass is tinted, so a light window's chrome is the page itself.
  glass: { background: "#f7f7f7", opacity: 0.85, blur: 24 },
}

export const dark: Palette = {
  text: {
    primary: "#ebebeb",
    secondary: "#ababab",
    muted: "#818181",
    faint: "#616161",
    inverse: "#171717",
    link: "#7dd3fc",
    skill: "#e8c547",
    mention: "#38bdf8",
    heading: "#f9a8c9",
  },
  background: {
    canvas: "#171717",
    surface: "#171717",
    // Content at 10% over the canvas: the same step as a lifted card.
    raised: "#2c2c2c",
    inset: "#1d1d1d",
    inverse: "#ebebeb",
    bubble: "#2c2c2c",
  },
  border: {
    subtle: "rgba(235, 235, 235, 0.07)",
    default: "rgba(235, 235, 235, 0.10)",
    strong: "rgba(235, 235, 235, 0.20)",
    focus: "#459bf7",
  },
  selection: {
    subtle: "rgba(235, 235, 235, 0.08)",
    default: "rgba(235, 235, 235, 0.10)",
    strong: "rgba(235, 235, 235, 0.12)",
    hover: "rgba(235, 235, 235, 0.15)",
    emphasis: "rgba(235, 235, 235, 0.20)",
  },
  action: {
    primary: "#ffffff",
    primaryText: "#000000",
    primaryPressed: "rgba(255, 255, 255, 0.90)",
    secondary: "rgba(235, 235, 235, 0.10)",
    secondaryText: "rgba(235, 235, 235, 0.80)",
    disabled: "rgba(235, 235, 235, 0.08)",
    disabledText: "rgba(235, 235, 235, 0.35)",
  },
  accent: {
    color: "#459bf7",
    text: "#000000",
    pressed: "#59a5f6",
  },
  formfield: {
    text: "#cbcbcb",
    ordinal: "#969696",
    selected: "#459bf7",
  },
  feedback: {
    info: { text: "#459bf7", background: "rgba(69, 155, 247, 0.15)", border: "rgba(69, 155, 247, 0.35)" },
    success: { text: "#34d399", background: "rgba(52, 211, 153, 0.15)", border: "rgba(52, 211, 153, 0.35)" },
    warning: { text: "#fbbf24", background: "rgba(251, 191, 36, 0.15)", border: "rgba(251, 191, 36, 0.35)" },
    danger: { text: "#f87171", background: "rgba(248, 113, 113, 0.15)", border: "rgba(248, 113, 113, 0.35)" },
  },
  status: {
    needsInput: "#fcd34d",
    working: "#459bf7",
    done: "#34d399",
    // Red-400, the same red as the danger feedback: a failed session is the alert.
    failed: "#f87171",
    draft: "#8c8c8c",
    idle: "#767676",
    // Dimmer than `feedback.danger` (#f87171), not lighter: on a dark page a
    // brighter red would out-shout the alert, and the diff's pale pink is taken.
    refused: "#e07a7a",
  },
  mode: {
    // Solid hexes, like every other text role.
    plan: { text: "#e7da7f", background: "rgba(253, 224, 71, 0.12)" },
    operator: { text: "#aad1e6", background: "rgba(56, 189, 248, 0.10)" },
    orchestrator: { text: "#dfbee7", background: "rgba(232, 121, 249, 0.10)" },
    draft: { text: "#ababab", background: "rgba(235, 235, 235, 0.05)" },
  },
  diff: {
    added: {
      marker: "#10b981",
      text: "#6ee7b7",
      background: "rgba(16, 185, 129, 0.15)",
      gutter: "rgba(16, 185, 129, 0.25)",
    },
    removed: {
      marker: "#f43f5e",
      text: "#fda4af",
      background: "rgba(244, 63, 94, 0.15)",
      gutter: "rgba(244, 63, 94, 0.25)",
    },
  },
  // The dark glass tint: the background mixed 90% toward black.
  glass: { background: "#151515", opacity: 0.85, blur: 24 },
}

/**
 * The two alternate diff palettes, per scheme. They replace only the diff roles,
 * so `resolve(scheme, { diff: "colorblind" })` swaps the pair on a request — the
 * choice belongs to a reader, not to the theme.
 */
export const diffAlternates: Record<Exclude<DiffPaletteName, "default">, Record<Scheme, DiffTokens>> = {
  colorblind: {
    light: {
      added: {
        marker: "#0969da",
        text: "#0550ae",
        background: "rgba(9, 105, 218, 0.15)",
        gutter: "rgba(9, 105, 218, 0.25)",
      },
      removed: {
        marker: "#bc4c00",
        text: "#953800",
        background: "rgba(188, 76, 0, 0.15)",
        gutter: "rgba(188, 76, 0, 0.25)",
      },
    },
    dark: {
      added: {
        marker: "#388bfd",
        text: "#79c0ff",
        background: "rgba(56, 139, 253, 0.15)",
        gutter: "rgba(56, 139, 253, 0.25)",
      },
      removed: {
        marker: "#db6d28",
        text: "#ffa657",
        background: "rgba(219, 109, 40, 0.15)",
        gutter: "rgba(219, 109, 40, 0.25)",
      },
    },
  },
  highContrast: {
    light: {
      added: {
        marker: "#0550ae",
        text: "#032563",
        background: "rgba(5, 80, 174, 0.28)",
        gutter: "rgba(5, 80, 174, 0.45)",
      },
      removed: {
        marker: "#953800",
        text: "#471700",
        background: "rgba(149, 56, 0, 0.28)",
        gutter: "rgba(149, 56, 0, 0.45)",
      },
    },
    dark: {
      added: {
        marker: "#58a6ff",
        text: "#cae8ff",
        background: "rgba(88, 166, 255, 0.28)",
        gutter: "rgba(88, 166, 255, 0.45)",
      },
      removed: {
        marker: "#f0883e",
        text: "#ffdfb6",
        background: "rgba(240, 136, 62, 0.28)",
        gutter: "rgba(240, 136, 62, 0.45)",
      },
    },
  },
}

/** Accent swatches for appearance settings, shown after the default `accent.color`. */
export const accentPresets: readonly string[] = ["#4da3f5", "#8b5cf6", "#ec4899", "#ef4444", "#f59e0b", "#10b981"]

/**
 * Project identity colours. Index 0 is the neutral meaning "no project";
 * `projectColor` only returns the eight saturated hues after it. The same hexes
 * are used in both schemes.
 */
export const projectColors: readonly string[] = [
  "#8b949c",
  "#459bf7",
  "#ea603e",
  "#f4c025",
  "#39c66d",
  "#e25a9e",
  "#b069d3",
  "#37beb3",
  "#ef8539",
]
