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
 * Two palettes, one per scheme. They carry no semantics of their own — the role
 * each value plays is assigned in `resolve.ts`, so a value can be swapped for a
 * different scheme without touching a screen.
 *
 * The values are MonoCode's (MIT; see the repository NOTICE). Its rule is that
 * every neutral is mixed out of one content colour over one background, so the
 * hexes below are that mix computed against `background.canvas` (`#ebebeb` on
 * `#171717` when dark, `#2e2e2e` on `#f7f7f7` when light) and the roles that
 * have to layer over an unknown surface stay `rgba()` of the same content ink.
 * The mode pills are the exception in the other direction: they are the
 * reference's own hues, mixed at the alpha its pills use because a pill lands on
 * the composer's surface, which is not the canvas.
 *
 * Contrast is aimed at WCAG AA for body text: `text.primary` and
 * `text.secondary` on `background.canvas` and `background.surface`, and the
 * feedback pairs, are all at or above 4.5:1. The muted steps below them are
 * deliberately dim in both schemes — they carry metadata, not prose.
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
  /** The window-chrome tint: the reference's glass, which both clients paint opaque. */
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
    // The light ladder is gentler, but the reader's own message is the one
    // fill the reference holds at 10% in both schemes.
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
    // One step darker than the reference's light ink, the way every dark-first
    // tone in this palette is: its red-400 has no contrast on a light page.
    failed: "#be123c",
    draft: "#888888",
    idle: "#9d9d9d",
    // Deeper than `feedback.danger` (#be123c) rather than brighter: on a light
    // page a revoke is a standing state, and only the alert red should shout.
    refused: "#9f1239",
  },
  mode: {
    // The reference's pills: yellow-700 on yellow-300/12, sky-700 on
    // sky-500/15, fuchsia-700 on fuchsia-500/15, and the neutral Draft. Plan
    // is one step down its own ramp (yellow-800) so its label clears the
    // contrast its neighbours clear; Draft keeps the content/70 the reference
    // gives it, which is the ink every secondary label already uses.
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
  // The reference only tints its dark glass, so a light window's chrome is the
  // page itself, painted opaque.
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
    // The reference's raised fill is the base step of its selection ladder —
    // content at 10% over the canvas — which is also the fill of its user
    // bubble. Light reaches the same step at 6%, because its ladder is gentler.
    raised: "#2c2c2c",
    inset: "#1d1d1d",
    inverse: "#ebebeb",
    // Content at 10%, the same step as a lifted card, which is what the
    // reference's user bubble paints with until an accent replaces it.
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
    // The reference's failure tone, red-400, which is the same red its alert
    // feedback uses: a failed session is the alert.
    failed: "#f87171",
    draft: "#8c8c8c",
    idle: "#767676",
    // Dimmer than `feedback.danger` (#f87171), not lighter: on a dark page a
    // brighter red would out-shout the alert, and the diff's pale pink is taken.
    refused: "#e07a7a",
  },
  mode: {
    // The reference's pills, with its 90%-opacity text mixed against the
    // canvas so the palette stays in solid hexes like every other text role.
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
  // The reference's dark glass: its background mixed 90% of the way to black,
  // the tint the native host applies at `opacity` with a `blur` radius.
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

/**
 * The accent swatches the reference offers in appearance settings. The default
 * accent (`accent.color`) sits ahead of these in the reference's picker, so a
 * settings surface shows the default plus this row.
 */
export const accentPresets: readonly string[] = [
  "#4da3f5",
  "#8b5cf6",
  "#ec4899",
  "#ef4444",
  "#f59e0b",
  "#10b981",
]

/**
 * The reference's identity colours for a project, one of which its tab-group
 * hash paints a project with. The order is the reference's own: index 0 is the
 * neutral that means "no project", and `projectColor` only ever returns the
 * saturated eight after it.
 *
 * The reference stores these as HSL and uses them in both schemes unchanged;
 * they are hexes here so the palette stays one colour grammar, and they are
 * identical in light and dark for the same reason.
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
