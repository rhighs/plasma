/**
 * The semantic token surface for the remote clients.
 *
 * A screen asks for a role — `background.surface`, `text.muted`, `feedback.danger.text`
 * — and never for a colour. The roles are the contract; the palettes below are one
 * resolution of it. Adding a role here is the only way to add a colour to a screen,
 * so a new surface cannot quietly introduce a literal.
 *
 * Deliberately small: text, background, border, action, feedback, plus the
 * spacing/radius/type scales a layout needs to stay consistent without a second
 * design system arriving one component at a time.
 */
export type Scheme = "light" | "dark"

export interface TextTokens {
  /** Body and headings. */
  readonly primary: string
  /** Supporting labels: field hints, timestamps, secondary rows. */
  readonly secondary: string
  /** Present but de-emphasised: placeholder text, disabled values, metadata. */
  readonly muted: string
  /** Text on `background.inverse` or on `action.primary`. */
  readonly inverse: string
  readonly link: string
}

export interface BackgroundTokens {
  /** The window behind everything. */
  readonly canvas: string
  /** Panels and rows that sit on the canvas. */
  readonly surface: string
  /** Anything that must read as lifted from a surface: a menu, a selected row. */
  readonly raised: string
  /** Wells inside a surface: code, quoted text, empty states. */
  readonly inset: string
  /** The opposite of the canvas, for a strip that must stand out. */
  readonly inverse: string
}

export interface BorderTokens {
  /** Hairlines between rows of the same surface. */
  readonly subtle: string
  /** The default outline of a panel or control. */
  readonly default: string
  /** Emphasis: a selected row, a hovered control. */
  readonly strong: string
  /** The ring on a focused control. */
  readonly focus: string
}

export interface ActionTokens {
  readonly primary: string
  readonly primaryText: string
  readonly primaryPressed: string
  readonly secondary: string
  readonly secondaryText: string
  readonly disabled: string
  readonly disabledText: string
}

/** An outcome or status message: the only place feedback colour appears. */
export interface FeedbackState {
  readonly text: string
  readonly background: string
  readonly border: string
}

export interface FeedbackTokens {
  /** Neutral information: a reconnect note, an explanation. */
  readonly info: FeedbackState
  readonly success: FeedbackState
  /** Something is degraded but usable: offline, stale, degraded. */
  readonly warning: FeedbackState
  /** Something failed or is refused. */
  readonly danger: FeedbackState
}

export interface SpaceTokens {
  readonly xs: number
  readonly sm: number
  readonly md: number
  readonly lg: number
  readonly xl: number
  readonly xxl: number
}

export interface RadiusTokens {
  readonly sm: number
  readonly md: number
  readonly lg: number
  /** Fully rounded: status dots, chips. */
  readonly pill: number
}

export interface TypeTokens {
  readonly size: {
    readonly xs: number
    readonly sm: number
    readonly md: number
    readonly lg: number
    readonly xl: number
  }
  readonly weight: {
    readonly regular: "400"
    readonly medium: "500"
    readonly semibold: "600"
  }
  readonly lineHeight: {
    readonly tight: number
    readonly normal: number
  }
}

export interface Theme {
  readonly scheme: Scheme
  readonly text: TextTokens
  readonly background: BackgroundTokens
  readonly border: BorderTokens
  readonly action: ActionTokens
  readonly feedback: FeedbackTokens
  readonly space: SpaceTokens
  readonly radius: RadiusTokens
  readonly type: TypeTokens
}
