//! Syntax highlighting for visible code blocks only.
//!
//! Highlighting is expensive, so a block is highlighted only while it is being
//! drawn, and the result is cached by `(block, fence, language, revision, width, theme)`.
//! A committed block is drawn once when it is committed and never highlighted
//! again. Streaming (unclosed) fences are never highlighted.

use crate::layout::{clip_line, expand_tabs};
use crate::sanitise::sanitise;
use crate::theme::Theme;
use plasma_tui_core::BlockId;
use ratatui::text::{Line, Span};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme as SyntectTheme};
use syntect::parsing::SyntaxSet;
use two_face::theme::{EmbeddedThemeName, extra};

/// How many highlighted fences are retained under LRU eviction.
const CACHE_LIMIT: usize = 128;

struct Assets {
    syntaxes: SyntaxSet,
    dark: SyntectTheme,
    light: SyntectTheme,
}

static ASSETS: OnceLock<Assets> = OnceLock::new();

fn assets() -> &'static Assets {
    ASSETS.get_or_init(|| {
        let themes = extra();
        Assets {
            syntaxes: two_face::syntax::extra_newlines(),
            dark: themes.get(EmbeddedThemeName::Base16OceanDark).clone(),
            light: themes.get(EmbeddedThemeName::InspiredGithub).clone(),
        }
    })
}

/// Decompress syntax definitions and themes on a background thread so the
/// first visible code fence does not stall rendering.
pub fn warm_async() {
    if ASSETS.get().is_some() {
        return;
    }
    static WARMED: OnceLock<()> = OnceLock::new();
    WARMED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("plasma-highlight-warm".into())
            .spawn(|| {
                let _ = assets();
            });
    });
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    block: BlockId,
    fence: usize,
    language: Option<String>,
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
/// The process-wide syntax set and colour themes load lazily on the first
/// highlighted fence (or on a background thread via [`warm_async`] after the
/// first frame draws), so startup never pays for them before rendering.
pub struct Highlighter {
    loaded: bool,
    cache: HashMap<Key, (u64, Vec<Line<'static>>)>,
    clock: u64,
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
            loaded: false,
            cache: HashMap::new(),
            clock: 0,
            computed: 0,
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    /// How many fences were actually highlighted. Tests assert that an
    /// invisible block costs nothing.
    pub fn computed(&self) -> u64 {
        self.computed
    }

    /// Whether this highlighter has loaded syntax highlighting for a fence.
    /// Tests assert a launch without highlighted code never loads it.
    pub fn loaded(&self) -> bool {
        self.loaded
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
            language: code.language.map(str::to_owned),
            revision,
            width,
            theme,
        };
        let tick = self.tick();
        if let Some((last_used, lines)) = self.cache.get_mut(&key) {
            *last_used = tick;
            return lines.clone();
        }
        if self.cache.len() >= CACHE_LIMIT
            && let Some(evict) = self
                .cache
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
        {
            self.cache.remove(&evict);
        }
        self.computed = self.computed.saturating_add(1);
        self.loaded = true;
        let assets = assets();
        let palette = if theme.light() {
            &assets.light
        } else {
            &assets.dark
        };
        let lines = highlight_with(
            &assets.syntaxes,
            palette,
            code.language,
            code.text,
            width,
            theme,
        );
        self.cache.insert(key, (tick, lines.clone()));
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

#[cfg(test)]
mod tests {
    use super::{ASSETS, Code, Highlighter, warm_async};
    use crate::theme::{ColorTier, GlyphTier, Theme};
    use plasma_tui_core::BlockId;

    #[test]
    fn invisible_fence_does_not_load_highlighter_and_warm_async_populates_assets() {
        let mut hl = Highlighter::new();
        let block = BlockId::new("msg_1", 0);
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let code = Code {
            block: &block,
            fence: 0,
            language: Some("rust"),
            text: "fn main() {}",
        };

        let _ = hl.highlight(code, 80, theme, false);
        assert!(!hl.loaded());
        assert_eq!(hl.computed(), 0);

        warm_async();
        warm_async();

        let lines = hl.highlight(code, 80, theme, true);
        assert!(hl.loaded());
        assert_eq!(hl.computed(), 1);
        assert!(ASSETS.get().is_some());
        assert!(!lines.is_empty());
    }

    #[test]
    fn empty_and_post_sanitise_empty_inputs_emit_single_line() {
        let mut hl = Highlighter::new();
        let block = BlockId::new("msg_empty", 0);
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);

        for (fence, text) in [(0, ""), (1, "\x1b[31m\x1b[0m")] {
            let lines = hl.highlight(
                Code {
                    block: &block,
                    fence,
                    language: Some("rust"),
                    text,
                },
                80,
                theme,
                true,
            );
            assert_eq!(lines.len(), 1, "fence={fence} should produce 1 empty line");
            assert!(lines[0].spans.is_empty());
        }
    }

    #[test]
    fn differing_language_tags_do_not_collide_in_cache() {
        let mut hl = Highlighter::new();
        let block = BlockId::new("msg_lang", 0);
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let text = "def fn(x): return x";

        let rust_lines = hl.highlight(
            Code {
                block: &block,
                fence: 0,
                language: Some("rust"),
                text,
            },
            80,
            theme,
            true,
        );
        let python_lines = hl.highlight(
            Code {
                block: &block,
                fence: 0,
                language: Some("python"),
                text,
            },
            80,
            theme,
            true,
        );
        let plain_lines = hl.highlight(
            Code {
                block: &block,
                fence: 0,
                language: None,
                text,
            },
            80,
            theme,
            true,
        );

        assert_eq!(hl.computed(), 3);
        assert_eq!(hl.cached(), 3);
        assert_ne!(rust_lines, python_lines);
        assert_ne!(python_lines, plain_lines);

        let python_cached = hl.highlight(
            Code {
                block: &block,
                fence: 0,
                language: Some("python"),
                text,
            },
            80,
            theme,
            true,
        );
        assert_eq!(python_cached, python_lines);
        assert_eq!(hl.computed(), 3);
    }

    #[test]
    fn highlighter_evicts_least_recently_used_entry_without_clearing_cache() {
        use super::CACHE_LIMIT;
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let mut hl = Highlighter::new();
        let blocks: Vec<BlockId> = (0..=CACHE_LIMIT)
            .map(|i| BlockId::new(format!("msg_{i}"), 0))
            .collect();

        for (i, block) in blocks.iter().take(CACHE_LIMIT).enumerate() {
            let text = format!("let x = {i};");
            hl.highlight(
                Code {
                    block,
                    fence: 0,
                    language: Some("rust"),
                    text: &text,
                },
                80,
                theme,
                true,
            );
        }
        let limit = CACHE_LIMIT as u64;
        assert_eq!(hl.cached(), CACHE_LIMIT);
        assert_eq!(hl.computed(), limit);

        // Touch block 0 so block 1 becomes the least recently used entry.
        hl.highlight(
            Code {
                block: &blocks[0],
                fence: 0,
                language: Some("rust"),
                text: "let x = 0;",
            },
            80,
            theme,
            true,
        );
        assert_eq!(hl.computed(), limit);

        // Insert one more entry past CACHE_LIMIT: evicts only 1 entry (block 1), keeping CACHE_LIMIT entries.
        let extra = format!("let x = {CACHE_LIMIT};");
        hl.highlight(
            Code {
                block: &blocks[CACHE_LIMIT],
                fence: 0,
                language: Some("rust"),
                text: &extra,
            },
            80,
            theme,
            true,
        );
        assert_eq!(hl.cached(), CACHE_LIMIT);
        assert_eq!(hl.computed(), limit + 1);

        // Block 0 must still hit cache; block 1 was evicted and recomputes.
        hl.highlight(
            Code {
                block: &blocks[0],
                fence: 0,
                language: Some("rust"),
                text: "let x = 0;",
            },
            80,
            theme,
            true,
        );
        assert_eq!(hl.computed(), limit + 1);

        hl.highlight(
            Code {
                block: &blocks[1],
                fence: 0,
                language: Some("rust"),
                text: "let x = 1;",
            },
            80,
            theme,
            true,
        );
        assert_eq!(hl.computed(), limit + 2);
    }
}
