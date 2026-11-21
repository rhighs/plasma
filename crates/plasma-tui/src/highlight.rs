//! Syntax highlighting for visible code blocks only.
//!
//! Highlighting is expensive, so a block is highlighted only while it is being
//! drawn, and the result is cached by `(block, fence, revision, width, theme)`.
//! A committed block is drawn once when it is committed and never highlighted
//! again. Streaming (unclosed) fences are never highlighted.

use crate::layout::{clip_line, expand_tabs};
use crate::sanitise::sanitise;
use crate::theme::Theme;
use plasma_tui_core::BlockId;
use ratatui::text::{Line, Span};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme as SyntectTheme};
use syntect::parsing::SyntaxSet;
use two_face::theme::{EmbeddedThemeName, extra};

/// How many highlighted fences are retained before the cache is cleared.
const CACHE_LIMIT: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    block: BlockId,
    fence: usize,
    revision: u64,
    width: u16,
    theme: Theme,
}

/// One code fence to highlight.
#[derive(Debug, Clone, Copy)]
pub struct Code<'a> {
    pub block: &'a BlockId,
    pub fence: usize,
    pub language: Option<&'a str>,
    pub text: &'a str,
}

/// Highlight one block's code with syntect, quantised to the theme tier.
///
/// The syntax set and the colour theme load on the first highlighted fence,
/// so a launch that shows no code never pays for them.
pub struct Highlighter {
    syntaxes: OnceCell<SyntaxSet>,
    dark: OnceCell<SyntectTheme>,
    light: OnceCell<SyntectTheme>,
    cache: HashMap<Key, Vec<Line<'static>>>,
    computed: u64,
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl Highlighter {
    pub fn new() -> Self {
        Self {
            syntaxes: OnceCell::new(),
            dark: OnceCell::new(),
            light: OnceCell::new(),
            cache: HashMap::new(),
            computed: 0,
        }
    }

    /// How many fences were actually highlighted. Tests assert that an
    /// invisible block costs nothing.
    pub fn computed(&self) -> u64 {
        self.computed
    }

    /// Whether the syntax set was loaded. Tests assert a launch without
    /// highlighted code never loads it.
    pub fn loaded(&self) -> bool {
        self.syntaxes.get().is_some()
    }

    pub fn cached(&self) -> usize {
        self.cache.len()
    }

    /// Highlight a closed code fence.
    pub fn highlight(
        &mut self,
        code: Code<'_>,
        width: u16,
        theme: Theme,
        visible: bool,
    ) -> Vec<Line<'static>> {
        let revision = revision(code.text);
        if !visible {
            return plain(code.text, width, theme);
        }
        let key = Key {
            block: code.block.clone(),
            fence: code.fence,
            revision,
            width,
            theme,
        };
        if let Some(lines) = self.cache.get(&key) {
            return lines.clone();
        }
        if self.cache.len() >= CACHE_LIMIT {
            self.cache.clear();
        }
        self.computed = self.computed.saturating_add(1);
        let syntaxes = self.syntaxes.get_or_init(two_face::syntax::extra_newlines);
        let palette = if theme.light() {
            self.light
                .get_or_init(|| extra().get(EmbeddedThemeName::InspiredGithub).clone())
        } else {
            self.dark
                .get_or_init(|| extra().get(EmbeddedThemeName::Base16OceanDark).clone())
        };
        let lines = highlight_with(syntaxes, palette, code.language, code.text, width, theme);
        self.cache.insert(key, lines.clone());
        lines
    }
}

fn highlight_with(
    syntaxes: &SyntaxSet,
    palette: &SyntectTheme,
    language: Option<&str>,
    code: &str,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let Some(syntax) = language
        .and_then(|language| language.split_whitespace().next())
        .and_then(|token| {
            syntaxes
                .find_syntax_by_token(token)
                .or_else(|| syntaxes.find_syntax_by_extension(token))
        })
    else {
        return plain(code, width, theme);
    };
    let mut highlighter = HighlightLines::new(syntax, palette);
    let plain_text = palette.settings.foreground;
    let mut lines = Vec::new();
    let code = expand_tabs(&sanitise(code));
    for raw in code.split('\n') {
        let with_newline = format!("{raw}\n");
        let Ok(regions) = highlighter.highlight_line(with_newline.as_str(), syntaxes) else {
            return plain(&code, width, theme);
        };
        let mut spans = Vec::new();
        for (style, text) in regions {
            let text = sanitise(text.trim_end_matches(['\n', '\r']));
            if text.is_empty() {
                continue;
            }
            spans.push(Span::styled(text, convert(style, plain_text, theme)));
        }
        lines.push(clip_line(Line::from(spans), width, theme));
    }
    if code.is_empty() {
        lines.push(Line::default());
    }
    lines
}

/// Map one highlighted region to a ratatui style. The palette's plain
/// foreground becomes the terminal's own, like body text, so identifiers read
/// on any background; only accent scopes keep a colour.
fn convert(
    style: syntect::highlighting::Style,
    plain_text: Option<syntect::highlighting::Color>,
    theme: Theme,
) -> ratatui::style::Style {
    let mut converted = match theme.color_tier() {
        crate::theme::ColorTier::Mono => ratatui::style::Style::default(),
        _ if plain_text == Some(style.foreground) => {
            ratatui::style::Style::default().fg(ratatui::style::Color::Reset)
        }
        _ => {
            let (red, green, blue) = (style.foreground.r, style.foreground.g, style.foreground.b);
            ratatui::style::Style::default().fg(match theme.color_tier() {
                crate::theme::ColorTier::TrueColor => ratatui::style::Color::Rgb(red, green, blue),
                crate::theme::ColorTier::Ansi256 => {
                    ratatui::style::Color::Indexed(crate::theme::nearest_256(red, green, blue))
                }
                crate::theme::ColorTier::Ansi16 => crate::theme::nearest_16(red, green, blue),
                crate::theme::ColorTier::Mono => ratatui::style::Color::Reset,
            })
        }
    };
    if style.font_style.contains(FontStyle::BOLD) {
        converted = converted.add_modifier(ratatui::style::Modifier::BOLD);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        converted = converted.add_modifier(ratatui::style::Modifier::ITALIC);
    }
    if style.font_style.contains(FontStyle::UNDERLINE) {
        converted = converted.add_modifier(ratatui::style::Modifier::UNDERLINED);
    }
    converted
}

fn plain(code: &str, width: u16, theme: Theme) -> Vec<Line<'static>> {
    code.split('\n')
        .map(|line| {
            clip_line(
                Line::from(Span::styled(
                    expand_tabs(&sanitise(line)),
                    theme.style(crate::theme::TextRole::Code),
                )),
                width,
                theme,
            )
        })
        .collect()
}

fn revision(code: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    code.hash(&mut hasher);
    hasher.finish()
}
