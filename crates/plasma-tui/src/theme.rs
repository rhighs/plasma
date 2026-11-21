//! The Console palette, colour tiers, glyph tiers and the fixed mark set.
//!
//! Colour carries state only: running, waiting, done, failed, queued. The one
//! identity hue is the user's own prompt, painted warm so it is findable when
//! scrolling back. Role identity is otherwise an emoji from a fixed inventory,
//! always reserved two cells, with an ASCII fallback. A tier never changes
//! layout: it only changes how the same semantic role is painted.

use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthStr;

/// How much colour the terminal can render.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorTier {
    TrueColor,
    Ansi256,
    Ansi16,
    Mono,
}

impl ColorTier {
    /// Resolve the tier from environment overrides.
    ///
    /// An explicit `PLASMA_COLOR` wins, `NO_COLOR` next, then `COLORTERM`,
    /// then `TERM`. Detection stays here so every renderer sees one value.
    /// `NO_COLOR` only removes colour: emphasis is applied by the renderer and
    /// survives because [`Theme::style`] carries no foreground in mono.
    pub fn detect(get: &impl Fn(&str) -> Option<String>) -> Self {
        if let Some(value) = get("PLASMA_COLOR")
            && let Some(tier) = Self::parse(&value)
        {
            return tier;
        }
        if get("NO_COLOR").is_some_and(|value| !value.is_empty()) {
            return Self::Mono;
        }
        let term = get("TERM").unwrap_or_default();
        if term.trim().eq_ignore_ascii_case("dumb") {
            return Self::Mono;
        }
        if let Some(colorterm) = get("COLORTERM") {
            let colorterm = colorterm.to_ascii_lowercase();
            if colorterm.contains("truecolor") || colorterm.contains("24bit") {
                return Self::TrueColor;
            }
        }
        let term = term.to_ascii_lowercase();
        if term.contains("truecolor") || term.contains("24bit") {
            return Self::TrueColor;
        }
        if term.contains("256color") || term.contains("256") {
            return Self::Ansi256;
        }
        // `TERM` absent, `xterm`, `screen`, `vt100` and anything unknown all get
        // the safe 16-colour tier: truecolor is claimed only on a real signal.
        Self::Ansi16
    }

    /// Parse an explicit override.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "truecolor" | "24bit" | "rgb" => Some(Self::TrueColor),
            "256" | "ansi256" => Some(Self::Ansi256),
            "16" | "ansi" | "ansi16" => Some(Self::Ansi16),
            "mono" | "none" | "off" => Some(Self::Mono),
            _ => None,
        }
    }
}

/// How the terminal draws blocks and rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlyphTier {
    Blocks,
    Ascii,
}

impl GlyphTier {
    /// Blocks unless the terminal or the locale cannot be trusted with them:
    /// a dumb terminal, the Linux virtual console or a DEC `vt*` terminal, or
    /// a locale whose character set is not UTF-8. An unset locale keeps
    /// blocks, since many terminals set none and still draw UTF-8.
    pub fn detect(get: &impl Fn(&str) -> Option<String>) -> Self {
        match get("PLASMA_GLYPHS").unwrap_or_default().as_str() {
            "ascii" => return Self::Ascii,
            "blocks" => return Self::Blocks,
            _ => {}
        }
        let term = get("TERM").unwrap_or_default();
        let dec = term
            .strip_prefix("vt")
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        if term == "dumb" || term == "linux" || dec {
            return Self::Ascii;
        }
        // The first non-empty of these decides the character set, as in libc.
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .filter_map(get)
            .find(|value| !value.is_empty());
        match locale {
            Some(locale) if !utf8(&locale) => Self::Ascii,
            _ => Self::Blocks,
        }
    }
}

fn utf8(locale: &str) -> bool {
    let locale = locale.to_ascii_lowercase();
    locale.contains("utf-8") || locale.contains("utf8")
}

/// The semantic colours. Nothing here is decorative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextRole {
    Primary,
    /// Strong emphasis in Markdown prose.
    ProseStrong,
    Dim,
    Faint,
    User,
    /// The user's own prompt in the transcript. Warmer than body text so it is
    /// findable when scrolling back through a long session.
    Prompt,
    Running,
    ResumedRunning,
    Waiting,
    Done,
    Failed,
    Queued,
    /// A row that cannot start until something else finishes.
    Blocked,
    BarFill,
    BarTrack,
    Code,
    /// Code inside a sentence, set on a subtle background.
    InlineCode,
    /// A measured value nearing its limit, such as a filling context window.
    Warning,
    /// A measured value at its limit.
    Error,
    /// The composer's prompt marker. It must read on any background, so it
    /// is drawn in the terminal's own foreground.
    ComposerMarker,
    /// The draft in the composer, in the terminal's own foreground.
    ComposerText,
    /// The rule that frames the composer.
    ComposerBorder,
    /// A recognized slash command in the draft.
    ComposerCommand,
    /// A collapsed paste in the draft, `[Pasted text #1 +42 lines]`; italic
    /// in every tier.
    ComposerPaste,
    /// A mode that is on, in a completion or settings row; bold in mono.
    ModeOn,
    /// The current value of a mode that is not a switch, such as the effort.
    ModeValue,
    /// The value typed into a form field, in the terminal's own foreground
    /// like the draft it replaces.
    FormText,
    /// A form field's numbered choice.
    FormOption,
    /// The number before a form choice.
    FormOrdinal,
    /// The highlighted or picked form choice and its selection marker.
    FormSelected,
    /// A line a diff adds.
    DiffAdded,
    /// A line a diff removes.
    DiffRemoved,
    /// The span that changed inside an added line; drawn reversed so it reads
    /// as a highlight on any background and survives mono.
    DiffAddedEmphasis,
    /// The span that changed inside a removed line.
    DiffRemovedEmphasis,
    /// A hunk header or the break between hunks.
    DiffHunk,
    /// The words of a diagram: node, participant and state names, labels.
    DiagramText,
    /// The frame of a diagram: box borders, lifelines, axes and groups.
    DiagramLine,
    /// What a diagram connects with: edges, messages and transitions.
    DiagramEdge,
    /// The live indicator of a model that is thinking.
    Thinking,
    /// An informational outcome, such as a confirmation on the status line.
    Info,
    /// Host resource measurements in the status bar.
    SystemStats,
    /// A warning outcome, such as a workflow warning or a stream that is
    /// reconnecting.
    FeedbackWarning,
    /// A failure outcome, such as a failed command or a lost connection.
    FeedbackError,
    /// Output the operator has not seen yet, such as new rows while scrolled.
    Attention,
    /// A search hit in the retained-history view; reversed in every tier.
    Match,
    /// The search hit the view is on; reversed, bold and underlined.
    MatchCurrent,
    /// The frame of a summoned overlay.
    OverlayBorder,
    /// The row under the pointer in a navigable list, with its pointer and
    /// the item it opens, such as the selected phase or agent of a workflow.
    Selected,
    /// An actionable row under the mouse.
    Hover,
    /// A surface's own name, such as a workflow's name over its phases.
    Title,
    /// Text plasma or an ACLP server added to the conversation on its own.
    Injection,
    /// A structural phase colour, used only by the workflow progress table.
    Phase(usize),
    ContextPartition(usize),
    Effort(u8),
}

/// The structural phase ramp. These hues never encode state; they only tell
/// adjacent phases apart in the one workflow table.
const PHASE_RAMP: [(u8, u8, u8); 6] = [
    (0x5b, 0x8d, 0xef),
    (0x4f, 0xb3, 0xbf),
    (0x8b, 0x7c, 0xf6),
    (0xc7, 0x7d, 0xba),
    (0x6f, 0xa8, 0xa0),
    (0x9a, 0x8f, 0x7a),
];

impl TextRole {
    /// The Console RGB value for a role.
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Primary | Self::User | Self::Hover => (0xe6, 0xe7, 0xea),
            Self::ProseStrong => (0x9c, 0xc7, 0xd7),
            Self::Prompt => (0xff, 0x8f, 0x2e),
            Self::Dim | Self::SystemStats => (0x8b, 0x90, 0x9c),
            // At least 3:1 on common dark backgrounds and on white.
            Self::Faint => (0x6b, 0x72, 0x80),
            Self::Running | Self::BarFill => (0xe9, 0xa1, 0x3b),
            Self::ResumedRunning => (0xbe, 0xa0, 0xff),
            Self::Waiting => (0x7a, 0xa7, 0xff),
            Self::Done | Self::ModeOn => (0x6f, 0xd3, 0x9a),
            Self::Failed => (0xef, 0x6f, 0x6b),
            Self::Queued => (0x8b, 0x90, 0x9c),
            Self::Blocked => (0xd9, 0x8c, 0x5f),
            Self::BarTrack => (0x5c, 0x63, 0x70),
            Self::Code | Self::InlineCode => (0xc8, 0xcc, 0xd6),
            Self::Warning => (0xe5, 0xc0, 0x7b),
            Self::Error => (0xef, 0x6f, 0x6b),
            Self::ComposerMarker | Self::ComposerText => (0xe6, 0xe7, 0xea),
            Self::ComposerBorder => (0x8b, 0x90, 0x9c),
            Self::FormText | Self::FormOption => (0xe6, 0xe7, 0xea),
            Self::FormOrdinal => (0x8b, 0x90, 0x9c),
            Self::FormSelected => (0x7a, 0xa7, 0xff),
            Self::DiffAdded => (0x6f, 0xd3, 0x9a),
            Self::DiffRemoved => (0xef, 0x6f, 0x6b),
            Self::DiffAddedEmphasis => (0x9b, 0xe8, 0xbb),
            Self::DiffRemovedEmphasis => (0xf6, 0x9a, 0x97),
            Self::DiffHunk => (0x7a, 0x8f, 0xb8),
            Self::DiagramText => (0xe6, 0xe7, 0xea),
            Self::DiagramLine => (0x8b, 0x90, 0x9c),
            Self::DiagramEdge => (0x86, 0xc8, 0xb4),
            Self::Thinking => (0xb3, 0x9d, 0xf2),
            Self::Injection => (0xc0, 0x84, 0xfc),
            Self::Info | Self::ModeValue | Self::ComposerPaste => (0xa6, 0xad, 0xbb),
            Self::FeedbackWarning => (0xe5, 0xc0, 0x7b),
            Self::FeedbackError => (0xef, 0x6f, 0x6b),
            Self::Attention => (0x5f, 0xc8, 0xd8),
            Self::Match => (0xe5, 0xc0, 0x7b),
            Self::MatchCurrent => (0xe9, 0xa1, 0x3b),
            Self::OverlayBorder => (0x8b, 0x90, 0x9c),
            Self::Selected | Self::Title | Self::ComposerCommand => (0x7a, 0xa7, 0xff),
            Self::Phase(index) | Self::ContextPartition(index) => {
                PHASE_RAMP[index % PHASE_RAMP.len()]
            }
            Self::Effort(level) => match level {
                0 => (0x8b, 0x90, 0x9c),
                1 => (0x6f, 0xd3, 0x9a),
                2 => (0x7a, 0xa7, 0xff),
                3 => (0xb3, 0x9d, 0xf2),
                4 => (0xe9, 0xa1, 0x3b),
                _ => (0xef, 0x6f, 0x6b),
            },
        }
    }

    /// The value for a light background: every state and feedback role
    /// darkened to at least 4.5:1 on white. Structural phase hues read on both
    /// backgrounds and keep their value.
    pub fn light_rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Dim
            | Self::SystemStats
            | Self::Queued
            | Self::ComposerBorder
            | Self::OverlayBorder
            | Self::FormOrdinal
            | Self::DiagramLine => (0x5f, 0x66, 0x72),
            Self::ProseStrong => (0x26, 0x5d, 0x72),
            Self::DiagramEdge => (0x0f, 0x76, 0x6e),
            Self::Running | Self::BarFill => (0xa3, 0x5c, 0x00),
            Self::Waiting
            | Self::FormSelected
            | Self::Selected
            | Self::Title
            | Self::ComposerCommand => (0x2f, 0x62, 0xc9),
            Self::Done | Self::DiffAdded | Self::ModeOn => (0x1a, 0x7f, 0x4b),
            Self::Failed | Self::Error | Self::DiffRemoved | Self::FeedbackError => {
                (0xc0, 0x36, 0x2f)
            }
            Self::Warning | Self::FeedbackWarning => (0x8a, 0x61, 0x00),
            Self::Prompt => (0xa6, 0x44, 0x00),
            Self::Blocked => (0x9a, 0x4a, 0x1f),
            Self::Attention => (0x00, 0x78, 0x8a),
            Self::Match => (0x8a, 0x61, 0x00),
            Self::MatchCurrent => (0xa3, 0x5c, 0x00),
            Self::Info | Self::ModeValue | Self::ComposerPaste => (0x5b, 0x62, 0x70),
            Self::ResumedRunning => (0x6a, 0x3e, 0xab),
            Self::Thinking => (0x6b, 0x4f, 0xc4),
            Self::Injection => (0x7e, 0x22, 0xce),
            Self::DiffHunk => (0x3d, 0x5a, 0x99),
            Self::DiffAddedEmphasis => (0x0d, 0x5c, 0x33),
            Self::DiffRemovedEmphasis => (0x8f, 0x1f, 0x1a),
            Self::BarTrack => (0xb8, 0xbc, 0xc4),
            other => other.rgb(),
        }
    }

    /// The 16-colour fallback is chosen by role, not by RGB distance: the muted
    /// Console palette is closer to grey than to its own hue.
    pub fn ansi16(self) -> Color {
        match self {
            Self::Primary | Self::User | Self::Code | Self::InlineCode | Self::Hover => {
                Color::Reset
            }
            Self::ComposerMarker | Self::ComposerText | Self::DiagramText => Color::Reset,
            Self::ProseStrong => Color::LightCyan,
            Self::DiagramEdge => Color::Cyan,
            Self::DiagramLine
            | Self::Dim
            | Self::SystemStats
            | Self::Faint
            | Self::Queued
            | Self::ComposerBorder
            | Self::OverlayBorder
            | Self::Info
            | Self::ModeValue
            | Self::ComposerPaste => Color::Gray,
            Self::Attention => Color::LightCyan,
            Self::Match => Color::LightYellow,
            Self::MatchCurrent => Color::Yellow,
            Self::Prompt => Color::LightRed,
            Self::Warning => Color::LightYellow,
            Self::Error | Self::FeedbackError => Color::LightRed,
            Self::FeedbackWarning => Color::LightYellow,
            Self::Blocked => Color::Magenta,
            // Decoration only: on some dark palettes DarkGray is the
            // background itself, so no text uses it.
            Self::BarTrack => Color::DarkGray,
            Self::Running | Self::BarFill => Color::Yellow,
            Self::ResumedRunning => Color::LightMagenta,
            Self::Waiting => Color::LightBlue,
            Self::Done | Self::ModeOn => Color::LightGreen,
            Self::Failed => Color::LightRed,
            Self::FormText | Self::FormOption => Color::Reset,
            Self::FormOrdinal => Color::Gray,
            Self::FormSelected | Self::Selected | Self::Title | Self::ComposerCommand => {
                Color::LightBlue
            }
            Self::DiffAdded => Color::Green,
            Self::DiffRemoved => Color::Red,
            Self::DiffAddedEmphasis => Color::LightGreen,
            Self::DiffRemovedEmphasis => Color::LightRed,
            Self::DiffHunk => Color::Cyan,
            Self::Thinking => Color::LightMagenta,
            Self::Injection => Color::Magenta,
            Self::Effort(level) => match level {
                0 => Color::Gray,
                1 => Color::LightGreen,
                2 => Color::LightBlue,
                3 => Color::LightMagenta,
                4 => Color::Yellow,
                _ => Color::LightRed,
            },
            Self::Phase(index) | Self::ContextPartition(index) => match index % PHASE_RAMP.len() {
                0 => Color::Blue,
                1 => Color::Cyan,
                2 => Color::Magenta,
                3 => Color::LightMagenta,
                4 => Color::LightCyan,
                _ => Color::Gray,
            },
        }
    }
}

/// A role mark from the fixed inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Planner,
    Explore,
    Build,
    Review,
    Verify,
    Run,
}

impl Role {
    /// Map an agent name onto the fixed inventory. Unknown names use the run
    /// mark rather than introducing a new emoji.
    pub fn from_agent(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "plan" | "planner" => Self::Planner,
            "explore" | "explorer" | "explore-code" => Self::Explore,
            "build" | "builder" | "general" | "code" => Self::Build,
            "review" | "reviewer" => Self::Review,
            "verify" | "verifier" | "test" | "tester" => Self::Verify,
            _ => Self::Run,
        }
    }

    fn emoji(self) -> &'static str {
        match self {
            Self::Planner => "🧭",
            Self::Explore => "🔎",
            Self::Build => "🛠\u{fe0f}",
            Self::Review => "🔍",
            Self::Verify => "🧪",
            Self::Run => "⚙\u{fe0f}",
        }
    }

    fn ascii(self) -> &'static str {
        match self {
            Self::Planner => "pl",
            Self::Explore => "ex",
            Self::Build => "bu",
            Self::Review => "re",
            Self::Verify => "ve",
            Self::Run => "ru",
        }
    }
}

/// One reserved mark. The cell count is fixed so every tier keeps its columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub text: &'static str,
    pub cells: u16,
}

impl Mark {
    /// The mark padded to its reserved width.
    pub fn padded(self) -> String {
        let width = usize::from(self.cells);
        let measured = UnicodeWidthStr::width(self.text);
        let padding = width.saturating_sub(measured);
        let mut out = String::with_capacity(self.text.len().saturating_add(padding));
        out.push_str(self.text);
        out.extend(std::iter::repeat_n(' ', padding));
        out
    }
}

/// Whether role emoji are allowed. Turning them off keeps the two-cell layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Theme {
    color: ColorTier,
    glyph: GlyphTier,
    emoji: bool,
    /// The terminal draws OSC 8 hyperlinks.
    links: bool,
    /// The terminal background is light, so state colours take their
    /// darker values.
    light: bool,
    opaque: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            color: ColorTier::TrueColor,
            glyph: GlyphTier::Blocks,
            emoji: true,
            links: false,
            light: false,
            opaque: false,
        }
    }
}

/// Whether to write OSC 8 hyperlinks: `PLASMA_HYPERLINKS` (`on`/`off`) wins.
/// Terminal.app, the Linux console, dumb terminals and multiplexers (which
/// drop OSC 8 unless configured) get plain text with the URL instead.
pub fn hyperlinks(get: &impl Fn(&str) -> Option<String>) -> bool {
    match get("PLASMA_HYPERLINKS").as_deref().map(str::trim) {
        Some("on" | "1") => return true,
        Some("off" | "0") => return false,
        _ => {}
    }
    let term = get("TERM").unwrap_or_default();
    let multiplexed = get("TMUX").is_some_and(|value| !value.is_empty())
        || term.starts_with("screen")
        || term.starts_with("tmux");
    !(multiplexed
        || term == "dumb"
        || term == "linux"
        || get("TERM_PROGRAM").as_deref() == Some("Apple_Terminal"))
}

/// Whether the terminal background is light: `PLASMA_BACKGROUND` (`light`
/// or `dark`) wins, then the background index of `COLORFGBG` (`fg;bg`), where
/// 7 and 15 are the light greys. Without either the background counts as dark.
pub fn light_background(get: &impl Fn(&str) -> Option<String>) -> bool {
    match get("PLASMA_BACKGROUND").as_deref().map(str::trim) {
        Some("light") => return true,
        Some("dark") => return false,
        _ => {}
    }
    get("COLORFGBG")
        .and_then(|value| value.rsplit(';').next()?.trim().parse::<u8>().ok())
        .is_some_and(|background| background == 7 || background == 15)
}

impl Theme {
    pub fn new(color: ColorTier, glyph: GlyphTier, emoji: bool) -> Self {
        Self {
            color,
            glyph,
            emoji,
            links: false,
            light: false,
            opaque: false,
        }
    }

    /// The same tiers with OSC 8 hyperlinks on or off.
    pub fn with_links(self, links: bool) -> Self {
        Self { links, ..self }
    }

    pub fn links(self) -> bool {
        self.links
    }

    /// The same tiers for a light (`true`) or a dark background.
    pub fn with_light_background(self, light: bool) -> Self {
        Self { light, ..self }
    }

    pub fn light(self) -> bool {
        self.light
    }

    /// The palette `[tui]` selects. v1 ships one semantic palette, so every
    /// theme name resolves to Console; the name is accepted, not rejected.
    /// `terminal.emoji` decides emoji when `PLASMA_EMOJI` does not.
    pub fn from_config(
        name: Option<&str>,
        emoji: Option<bool>,
        get: impl Fn(&str) -> Option<String>,
    ) -> Self {
        // Only the tiers vary; the palette itself is always Console.
        let _ = name;
        Self::resolve(emoji, get)
    }

    /// Detect tiers from the environment, honouring every documented override.
    pub fn detect(get: impl Fn(&str) -> Option<String>) -> Self {
        Self::resolve(None, get)
    }

    fn resolve(configured: Option<bool>, get: impl Fn(&str) -> Option<String>) -> Self {
        let glyph = GlyphTier::detect(&get);
        let requested = match get("PLASMA_EMOJI").as_deref() {
            Some("off" | "0") => Some(false),
            Some("on" | "1") => Some(true),
            _ => configured,
        };
        // Emoji need a terminal trusted with wide glyphs; the ascii tier never
        // gets them, whatever was asked.
        let emoji = glyph == GlyphTier::Blocks && requested.unwrap_or(true);
        Self {
            color: ColorTier::detect(&get),
            glyph,
            emoji,
            links: hyperlinks(&get),
            light: light_background(&get),
            opaque: get("PLASMA_THEME_BACKGROUND").as_deref() == Some("opaque"),
        }
    }

    pub fn with_color_tier(self, color: ColorTier) -> Self {
        Self { color, ..self }
    }

    pub fn background(self) -> Option<Color> {
        if !self.opaque || self.color == ColorTier::Mono {
            return None;
        }
        let (r, g, b) = if self.light {
            (255, 255, 255)
        } else {
            (30, 30, 30)
        };
        Some(match self.color {
            ColorTier::TrueColor => Color::Rgb(r, g, b),
            ColorTier::Ansi256 => Color::Indexed(nearest_256(r, g, b)),
            ColorTier::Ansi16 => {
                if self.light {
                    Color::White
                } else {
                    Color::Black
                }
            }
            ColorTier::Mono => unreachable!(),
        })
    }

    pub fn color_tier(self) -> ColorTier {
        self.color
    }

    pub fn glyph_tier(self) -> GlyphTier {
        self.glyph
    }

    pub fn emoji_enabled(self) -> bool {
        self.emoji
    }

    /// The foreground for a semantic role, or `None` in mono.
    pub fn fg(self, role: TextRole) -> Option<Color> {
        let (red, green, blue) = if self.light {
            role.light_rgb()
        } else {
            role.rgb()
        };
        match self.color {
            ColorTier::Mono => None,
            // Body text and the composer must stay legible on a light or a
            // dark background, which only the terminal's own foreground
            // guarantees.
            _ if matches!(
                role,
                TextRole::Primary
                    | TextRole::User
                    | TextRole::Code
                    | TextRole::InlineCode
                    | TextRole::ComposerMarker
                    | TextRole::ComposerText
                    | TextRole::FormText
                    | TextRole::FormOption
                    | TextRole::DiagramText
            ) =>
            {
                Some(if self.background().is_some() {
                    if self.light {
                        Color::Black
                    } else {
                        Color::White
                    }
                } else {
                    Color::Reset
                })
            }
            ColorTier::TrueColor => Some(Color::Rgb(red, green, blue)),
            ColorTier::Ansi256 => Some(Color::Indexed(nearest_256(red, green, blue))),
            ColorTier::Ansi16 if self.light => Some(on_light(role.ansi16())),
            ColorTier::Ansi16 => Some(role.ansi16()),
        }
    }

    /// The style for a semantic role. Emphasis survives mono.
    pub fn style(self, role: TextRole) -> Style {
        if role == TextRole::Hover {
            return Style::default().add_modifier(Modifier::UNDERLINED);
        }
        let style = match self.fg(role) {
            Some(color) => Style::default().fg(color),
            None => Style::default(),
        };
        match role {
            TextRole::DiffAddedEmphasis | TextRole::DiffRemovedEmphasis | TextRole::Match => {
                style.add_modifier(Modifier::REVERSED)
            }
            TextRole::MatchCurrent => {
                style.add_modifier(Modifier::REVERSED | Modifier::BOLD | Modifier::UNDERLINED)
            }
            TextRole::Thinking | TextRole::ComposerPaste => style.add_modifier(Modifier::ITALIC),
            // Without colour the selection still stands out.
            TextRole::Selected
            | TextRole::ComposerCommand
            | TextRole::ModeOn
            | TextRole::Injection
                if self.color == ColorTier::Mono =>
            {
                style.add_modifier(Modifier::BOLD)
            }
            TextRole::InlineCode => match self.code_background() {
                Some(color) => style.bg(color),
                None => style,
            },
            // Without colour, dim is the only hierarchy left for hints,
            // secondary labels and frames.
            TextRole::Faint
            | TextRole::Dim
            | TextRole::SystemStats
            | TextRole::Queued
            | TextRole::ComposerBorder
            | TextRole::OverlayBorder
            | TextRole::DiagramLine
                if self.color == ColorTier::Mono =>
            {
                style.add_modifier(Modifier::DIM)
            }
            _ => style,
        }
    }

    /// A background a step off the terminal's own, light or dark; none in mono.
    fn code_background(self) -> Option<Color> {
        let (red, green, blue) = if self.light {
            (0xe8, 0xea, 0xee)
        } else {
            (0x2c, 0x30, 0x38)
        };
        match self.color {
            ColorTier::Mono => None,
            ColorTier::TrueColor => Some(Color::Rgb(red, green, blue)),
            ColorTier::Ansi256 => Some(Color::Indexed(nearest_256(red, green, blue))),
            ColorTier::Ansi16 if self.light => Some(Color::Gray),
            ColorTier::Ansi16 => Some(Color::DarkGray),
        }
    }

    pub fn user_style(self) -> Style {
        self.style(TextRole::Prompt).add_modifier(Modifier::BOLD)
    }

    /// A phase's structural colour. Never used for a state.
    pub fn phase_style(self, index: usize) -> Style {
        self.style(TextRole::Phase(index))
    }

    pub fn partition_border(self) -> ratatui::symbols::border::Set<'static> {
        match self.glyph {
            GlyphTier::Blocks => ratatui::symbols::border::ROUNDED,
            GlyphTier::Ascii => ratatui::symbols::border::Set {
                top_left: "+",
                top_right: "+",
                bottom_left: "+",
                bottom_right: "+",
                vertical_left: "|",
                vertical_right: "|",
                horizontal_top: "-",
                horizontal_bottom: "-",
            },
        }
    }

    /// Reasoning is dim italic and never carries a glyph.
    pub fn reasoning_style(self) -> Style {
        self.style(TextRole::Dim).add_modifier(Modifier::ITALIC)
    }

    pub fn mark(self, role: Role) -> Mark {
        self.mark_text(if self.emoji {
            role.emoji()
        } else {
            role.ascii()
        })
    }

    fn mark_text(self, text: &'static str) -> Mark {
        Mark { text, cells: 2 }
    }

    pub fn check(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "✓",
            GlyphTier::Ascii => "+",
        }
    }

    pub fn user_mark(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "✦",
            GlyphTier::Ascii => ">",
        }
    }

    pub fn cross(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "✗",
            GlyphTier::Ascii => "x",
        }
    }

    pub fn bullet(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "•",
            GlyphTier::Ascii => "-",
        }
    }

    pub fn arrow(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "›",
            GlyphTier::Ascii => ">",
        }
    }

    pub fn cursor(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "█",
            GlyphTier::Ascii => "_",
        }
    }

    /// A settled success in a workflow's phases and agents.
    pub fn tick(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "✔",
            GlyphTier::Ascii => "+",
        }
    }

    /// A failed, skipped or blocked workflow agent or phase.
    pub fn heavy_cross(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "✘",
            GlyphTier::Ascii => "x",
        }
    }

    /// The selection pointer of the workflow view.
    pub fn pointer(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "❯",
            GlyphTier::Ascii => ">",
        }
    }

    /// Running work: an agent, a tool call or a run.
    pub fn dot(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "●",
            GlyphTier::Ascii => "*",
        }
    }

    /// Work waiting for a slot, or stopped before it finished.
    pub fn dotted(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "◌",
            GlyphTier::Ascii => "o",
        }
    }

    /// A run that is queued or paused.
    pub fn ring(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "◯",
            GlyphTier::Ascii => "o",
        }
    }

    /// One cell of a workflow progress bar.
    pub fn cell(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "⠿",
            GlyphTier::Ascii => "#",
        }
    }

    pub fn tree_branch(self, more: bool, end: bool) -> &'static str {
        match (self.glyph, more, end) {
            (GlyphTier::Blocks, true, true) => "├─ ",
            (GlyphTier::Blocks, false, true) => "└─ ",
            (GlyphTier::Blocks, true, false) => "│  ",
            (GlyphTier::Ascii, _, true) => "+- ",
            (GlyphTier::Ascii, true, false) => "|  ",
            (_, false, false) => "   ",
        }
    }

    /// The spinner frame for a clock reading in milliseconds, 80 ms a frame.
    pub fn spinner(self, now: f64) -> &'static str {
        const BRAILLE: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        const ASCII: [&str; 4] = ["|", "/", "-", "\\"];
        let frame = (now.max(0.0) / 80.0) as usize;
        match self.glyph {
            GlyphTier::Blocks => BRAILLE[frame % BRAILLE.len()],
            GlyphTier::Ascii => ASCII[frame % ASCII.len()],
        }
    }

    /// The key that expands or collapses a section.
    pub fn enter(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "⏎",
            GlyphTier::Ascii => "enter",
        }
    }

    /// The dash of a range such as `1–20`.
    pub fn range(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "–",
            GlyphTier::Ascii => "-",
        }
    }

    /// Box tees where two panes share a border: down from the top edge, up
    /// from the bottom edge.
    pub fn tees(self) -> [&'static str; 2] {
        match self.glyph {
            GlyphTier::Blocks => ["┬", "┴"],
            GlyphTier::Ascii => ["+", "+"],
        }
    }

    /// Points at rows above the view, the counterpart of [`Self::down`].
    pub fn left(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "←",
            GlyphTier::Ascii => "<",
        }
    }

    pub fn right(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "→",
            GlyphTier::Ascii => ">",
        }
    }

    pub fn up(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "↑",
            GlyphTier::Ascii => "^",
        }
    }

    pub fn separator(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "·",
            GlyphTier::Ascii => "-",
        }
    }

    pub fn ellipsis(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "…",
            GlyphTier::Ascii => "~",
        }
    }

    /// Points at rows below the view.
    pub fn down(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "↓",
            GlyphTier::Ascii => "v",
        }
    }

    /// Where injected text came from: `→ aclp(server)`.
    pub fn flow(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "→",
            GlyphTier::Ascii => "->",
        }
    }

    pub fn overflow(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "→",
            GlyphTier::Ascii => ">",
        }
    }

    /// Hangs a block's result under its header.
    pub fn elbow(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "⎿",
            GlyphTier::Ascii => "\\",
        }
    }

    /// The minus sign of a removed-line count.
    pub fn minus(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "−",
            GlyphTier::Ascii => "-",
        }
    }

    pub fn pipe(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "│",
            GlyphTier::Ascii => "|",
        }
    }

    /// One horizontal rule of the requested width.
    /// The composer box corners: top left, top right, bottom left, bottom
    /// right.
    pub fn corners(self) -> [&'static str; 4] {
        match self.glyph {
            GlyphTier::Blocks => ["╭", "╮", "╰", "╯"],
            GlyphTier::Ascii => ["+", "+", "+", "+"],
        }
    }

    /// The composer box's side border.
    pub fn vertical(self) -> &'static str {
        match self.glyph {
            GlyphTier::Blocks => "│",
            GlyphTier::Ascii => "|",
        }
    }

    /// A task list box, ticked or empty.
    pub fn checkbox(self, checked: bool) -> &'static str {
        match (self.glyph, checked) {
            (GlyphTier::Blocks, true) => "☑",
            (GlyphTier::Blocks, false) => "☐",
            (GlyphTier::Ascii, true) => "[x]",
            (GlyphTier::Ascii, false) => "[ ]",
        }
    }

    /// The heavier rule beside a top-level heading.
    pub fn heavy_rule(self, width: u16) -> String {
        let unit = match self.glyph {
            GlyphTier::Blocks => "━",
            GlyphTier::Ascii => "=",
        };
        unit.repeat(usize::from(width))
    }

    pub fn rule(self, width: u16) -> String {
        let unit = match self.glyph {
            GlyphTier::Blocks => "─",
            GlyphTier::Ascii => "-",
        };
        unit.repeat(usize::from(width))
    }

    /// A measured bar: filled cells in the running hue, the rest as track.
    pub fn hbar(self, filled: usize, cells: usize) -> (String, String) {
        let cells = cells.max(1);
        let filled = filled.min(cells);
        let (fill, track) = match self.glyph {
            GlyphTier::Blocks => ("━", "─"),
            GlyphTier::Ascii => ("=", "-"),
        };
        (fill.repeat(filled), track.repeat(cells - filled))
    }
}

/// A 16-colour value that reads on a light background: the bright variants
/// are pale on white, so they fall back to their normal ones, and grey text
/// darkens.
fn on_light(color: Color) -> Color {
    match color {
        Color::LightGreen => Color::Green,
        Color::LightYellow => Color::Yellow,
        Color::LightRed => Color::Red,
        Color::LightBlue => Color::Blue,
        Color::LightCyan => Color::Cyan,
        Color::LightMagenta => Color::Magenta,
        Color::Gray => Color::DarkGray,
        Color::DarkGray => Color::Gray,
        other => other,
    }
}

/// Nearest xterm-256 index for an RGB triple.
pub fn nearest_256(red: u8, green: u8, blue: u8) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let quantise = |value: u8| -> usize {
        LEVELS
            .iter()
            .enumerate()
            .min_by_key(|(_, level)| usize::from(value.abs_diff(**level)))
            .map_or(0, |(index, _)| index)
    };
    let (r, g, b) = (quantise(red), quantise(green), quantise(blue));
    let cube = 16 + 36 * r + 6 * g + b;
    let cube_rgb = (LEVELS[r], LEVELS[g], LEVELS[b]);
    let gray_index = {
        let average = (u16::from(red) + u16::from(green) + u16::from(blue)) / 3;
        ((average.saturating_sub(8)) / 10).min(23) as u8
    };
    let gray_level = 8 + u16::from(gray_index) * 10;
    let cube_distance = distance(cube_rgb, (red, green, blue));
    let gray_distance = distance(
        (gray_level as u8, gray_level as u8, gray_level as u8),
        (red, green, blue),
    );
    if gray_distance < cube_distance {
        232 + gray_index
    } else {
        cube as u8
    }
}

/// Nearest ANSI 16-colour index for an RGB triple.
pub fn nearest_16(red: u8, green: u8, blue: u8) -> Color {
    const PALETTE: [(Color, (u8, u8, u8)); 16] = [
        (Color::Black, (0, 0, 0)),
        (Color::Red, (128, 0, 0)),
        (Color::Green, (0, 128, 0)),
        (Color::Yellow, (128, 128, 0)),
        (Color::Blue, (0, 0, 128)),
        (Color::Magenta, (128, 0, 128)),
        (Color::Cyan, (0, 128, 128)),
        (Color::Gray, (192, 192, 192)),
        (Color::DarkGray, (128, 128, 128)),
        (Color::LightRed, (255, 0, 0)),
        (Color::LightGreen, (0, 255, 0)),
        (Color::LightYellow, (255, 255, 0)),
        (Color::LightBlue, (0, 0, 255)),
        (Color::LightMagenta, (255, 0, 255)),
        (Color::LightCyan, (0, 255, 255)),
        (Color::White, (255, 255, 255)),
    ];
    PALETTE
        .iter()
        .min_by_key(|(_, rgb)| distance(*rgb, (red, green, blue)))
        .map_or(Color::Reset, |(color, _)| *color)
}

fn distance(left: (u8, u8, u8), right: (u8, u8, u8)) -> u32 {
    let channel = |a: u8, b: u8| {
        let delta = i32::from(a) - i32::from(b);
        (delta * delta) as u32
    };
    channel(left.0, right.0) + channel(left.1, right.1) + channel(left.2, right.2)
}
