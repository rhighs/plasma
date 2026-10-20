/**
 * Semantic theme roles for the remote clients. Screens ask for a role such as
 * `background.surface`, never for a colour. Values follow MonoCode (MIT, see the
 * repository NOTICE).
 */
export type Scheme = "light" | "dark"

/**
 * Diff palettes: the default pair, a colorblind pairing (blue against orange),
 * and a high-contrast pair. Diff rows always pair the tint with a `+`/`-` glyph.
 */
export type DiffPaletteName = "default" | "colorblind" | "highContrast"

export interface TextTokens {
  /** Body and headings. */
  readonly primary: string
  /** Supporting labels: field hints, timestamps, secondary rows. */
  readonly secondary: string
  /** Present but de-emphasised: placeholder text, metadata, idle status. */
  readonly muted: string
  /** Barely there: disabled values, micro labels, diff line numbers. */
  readonly faint: string
  /** Text on `background.inverse` or on `action.primary`. */
  readonly inverse: string
  readonly link: string
  /** A command or skill token in the composer's highlight layer. */
  readonly skill: string
  /** An `@`-mention or an MCP server tag. */
  readonly mention: string
  /** A markdown heading inside an assistant reply. */
  readonly heading: string
}

export interface BackgroundTokens {
  /** The window behind everything. */
  readonly canvas: string
  /** Panels and rows that sit on the canvas. */
  readonly surface: string
  /** Anything that must read as lifted from a surface: a menu, a card, a code block. */
  readonly raised: string
  /** Wells inside a surface: an input, a quoted passage, an empty state. */
  readonly inset: string
  /** The opposite of the canvas, for a strip that must stand out. */
  readonly inverse: string
  /** The reader's own message: content ink at 10%, or the reader's accent at 24% when one is set. */
  readonly bubble: string
}

/**
 * The selection ladder: every fill that marks something as chosen, hovered or
 * emphasised, one ink-mix step at a time. These stay translucent because they
 * land on surfaces the theme does not know — a row inside a card, a chip inside
 * a bubble — and mixing at paint time is what keeps them consistent.
 */
export interface SelectionTokens {
  /** A faintly chosen icon or chip. */
  readonly subtle: string
  /** A selected row, tab or button fill. */
  readonly default: string
  /** The chosen option in a group that has competitors: a picked model, a picked mode. */
  readonly strong: string
  /** A row that is merely hovered. */
  readonly hover: string
  /** A card that demands attention: the approval card and its dashed outline. */
  readonly emphasis: string
}

export interface BorderTokens {
  /** The structural hairline: every column, row and panel separator. */
  readonly subtle: string
  /** The default outline of a panel or control. */
  readonly default: string
  /** Emphasis: a selected row, a raised card, a control that has focus. */
  readonly strong: string
  /** The ring reserved for keyboard focus. */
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

/**
 * The interactive accent: focus rings, the busy indicator, the active turn's
 * marker, the jump-to-latest control. A user-chosen accent replaces `color` and
 * the other two are derived from it (see `resolve`).
 */
export interface AccentTokens {
  readonly color: string
  /** Text or an icon on `color`, chosen by luminance so a custom accent stays legible. */
  readonly text: string
  readonly pressed: string
}

/** Form controls: the text a control holds, its ordinals, and its selection marker. */
export interface FormFieldTokens {
  /** The value inside a control while it is being edited. */
  readonly text: string
  /** Step numbers, list positions and counters. */
  readonly ordinal: string
  /** The marker on the chosen option: a check, a radio fill, a toggle track. */
  readonly selected: string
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

/**
 * Session and machine status: what a row paints its dot and label with. Every
 * state has its own role, including failed, so screens never borrow the feedback colours.
 */
export interface StatusTokens {
  /** Blocked on a person: an approval or a question. */
  readonly needsInput: string
  /** The agent is running. */
  readonly working: string
  /** Settled and finished. */
  readonly done: string
  /** A run that ended unsuccessfully. */
  readonly failed: string
  /** Written but not started. */
  readonly draft: string
  /** Nothing has happened yet. */
  readonly idle: string
  /**
   * A thing that is present but refused: a key that was revoked, a device that
   * may no longer act. One step quieter than `feedback.danger`, because this is
   * a standing state rather than an alert fired at the reader.
   */
  readonly refused: string
}

/** One leading-token mode: the pill the composer shows while the mode is on. */
export interface ModeTone {
  /** The pill's label and icon. */
  readonly text: string
  /**
   * The pill's fill. It stays an ink mix because a pill sits on the composer's
   * own surface rather than on the canvas.
   */
  readonly background: string
}

/**
 * Composer modes (`/plan`, `/operator`, `/orchestrator`, `/draft`), each with its
 * own hue. A client shows only the modes its machine advertises.
 */
export interface ModeTokens {
  readonly plan: ModeTone
  readonly operator: ModeTone
  readonly orchestrator: ModeTone
  readonly draft: ModeTone
}

/** One side of a diff: the added or the removed lines. */
export interface DiffSideTokens {
  /** The solid hue that marks the side. Never the only cue: a `+`/`-` glyph always accompanies it. */
  readonly marker: string
  /** Readable text on a diff row, for the code and for the `+n`/`-n` counts. */
  readonly text: string
  /** The row tint behind a line of this side. */
  readonly background: string
  /** The stronger tint behind the line-number gutter. */
  readonly gutter: string
}

export interface DiffTokens {
  readonly added: DiffSideTokens
  readonly removed: DiffSideTokens
}

/**
 * Project identity colours, hashed from the project path. They do not change with
 * the scheme; index 0 is the neutral for a caller with no project.
 */
export interface ProjectTokens {
  readonly palette: readonly string[]
}

/** One shadow recipe, in the shape React Native can apply on every target. */
export interface ShadowTokens {
  readonly color: string
  readonly opacity: number
  readonly offset: { readonly x: number; readonly y: number }
  readonly radius: number
  /** Android draws elevation as a material shadow; the other targets use the values above. */
  readonly elevation: number
}

/** Depth: flat by default, with structure from hairlines. Only floating surfaces get a shadow. */
export interface ElevationTokens {
  /** The default: no shadow at all. */
  readonly flat: ShadowTokens
  /** A control lifted off the page: the jump-to-latest affordance, a drag preview. */
  readonly raised: ShadowTokens
  /** A transient surface above everything: the toast stack, a floating tool row. */
  readonly floating: ShadowTokens
}

/**
 * The tint behind window chrome. Clients paint it opaque, because blur over a
 * live transcript is costly on a phone; `opacity` and `blur` are for hosts that can composite.
 */
export interface GlassTokens {
  readonly background: string
  /** The share of the tint kept when the host supplies it (0.85). */
  readonly opacity: number
  /** Blur radius in points (24). */
  readonly blur: number
}

export interface SpaceTokens {
  /** The micro step: a gap inside a chip, a hairline nudge. */
  readonly xxs: number
  readonly xs: number
  /** Half step above `xs` (6): a composer's outer frame, a tool detail's top margin. */
  readonly xsMid: number
  readonly sm: number
  /** Half step above `sm` (10): the inset of a tool detail's text. */
  readonly smMid: number
  readonly md: number
  readonly lg: number
  /** Half step above `lg` (20): the inline padding of a settings block. */
  readonly lgMid: number
  readonly xl: number
  readonly xxl: number
  /** The largest step: the padding under a settled turn, a section break. */
  readonly xxxl: number
}

export interface RadiusTokens {
  /** Chips and focus rings. */
  readonly xs: number
  /** Buttons, icon buttons, session cards, tabs, menu rows. */
  readonly sm: number
  /** Composer boxes, menu items, inline cards. */
  readonly md: number
  /** Code blocks, tables, diff preview cards, the queued-message card. */
  readonly lg: number
  /** Multi-line bubbles and approval cards. */
  readonly xl: number
  /** The floating composer card. */
  readonly xxl: number
  /** Fully rounded: status dots, pills, day separators. */
  readonly pill: number
}

export interface TypeTokens {
  readonly size: {
    /** Diff line numbers, tab meta lines, micro headers. */
    readonly micro: number
    /** Status rows, file paths, small buttons. */
    readonly xs: number
    /** Sidebar and search labels, code blocks, tables, popover bodies. */
    readonly sm: number
    /** The transcript body, tool labels, the shared controls. */
    readonly md: number
    /** Message prose, the composer's own text, action words. */
    readonly lg: number
    /** The floating composer's prompt. */
    readonly xl: number
    /** An empty-session heading, a markdown h2. */
    readonly heading: number
    /** A markdown h1. */
    readonly title: number
    /** A message that is nothing but emoji. */
    readonly emoji: number
  }
  readonly weight: {
    readonly regular: "400"
    readonly medium: "500"
    readonly semibold: "600"
    /** The `+`/`-` glyph in a diff, and other single-character emphasis. */
    readonly bold: "700"
  }
  readonly lineHeight: {
    /** A compact label. */
    readonly label: number
    /** Tool rows and the composer field (20 on 13, 22 on 14). */
    readonly normal: number
    /** Agent prose and the user's own message (24 on 14). */
    readonly prose: number
  }
}

export interface Theme {
  readonly scheme: Scheme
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
  readonly diff: DiffTokens
  readonly project: ProjectTokens
  readonly elevation: ElevationTokens
  readonly glass: GlassTokens
  readonly space: SpaceTokens
  readonly radius: RadiusTokens
  readonly type: TypeTokens
}

/**
 * A custom theme: any role a settings surface can change, with everything left
 * out falling back to the scheme's palette. Every group is partial, so an
 * accent picker can replace `accent.text` without respecifying `accent.color`.
 */
export interface ThemeOverride {
  readonly text?: Partial<TextTokens>
  readonly background?: Partial<BackgroundTokens>
  readonly border?: Partial<BorderTokens>
  readonly selection?: Partial<SelectionTokens>
  readonly action?: Partial<ActionTokens>
  readonly accent?: Partial<AccentTokens>
  readonly formfield?: Partial<FormFieldTokens>
  readonly feedback?: {
    readonly info?: Partial<FeedbackState>
    readonly success?: Partial<FeedbackState>
    readonly warning?: Partial<FeedbackState>
    readonly danger?: Partial<FeedbackState>
  }
  readonly status?: Partial<StatusTokens>
  readonly mode?: {
    readonly plan?: Partial<ModeTone>
    readonly operator?: Partial<ModeTone>
    readonly orchestrator?: Partial<ModeTone>
    readonly draft?: Partial<ModeTone>
  }
  readonly diff?: {
    readonly added?: Partial<DiffSideTokens>
    readonly removed?: Partial<DiffSideTokens>
  }
  /** A caller that wants its own project colours replaces the whole palette. */
  readonly project?: {
    readonly palette?: readonly string[]
  }
  readonly elevation?: {
    readonly flat?: Partial<ShadowTokens>
    readonly raised?: Partial<ShadowTokens>
    readonly floating?: Partial<ShadowTokens>
  }
  readonly glass?: Partial<GlassTokens>
  readonly space?: Partial<SpaceTokens>
  readonly radius?: Partial<RadiusTokens>
  readonly type?: {
    readonly size?: Partial<TypeTokens["size"]>
    readonly weight?: Partial<TypeTokens["weight"]>
    readonly lineHeight?: Partial<TypeTokens["lineHeight"]>
  }
}
