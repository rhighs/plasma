//! Streaming markdown with a frozen prefix and an open tail.
//!
//! A completed block is parsed once. While a block streams, everything up to
//! the last paragraph break is parsed once and frozen; only the tail after it is
//! parsed again. A table that has not been closed is held back entirely so the
//! reader never sees half a table, and a streaming code fence renders plain
//! until it closes.

use crate::highlight::Highlighter;
use crate::layout::{blank, clip_line, expand_tabs, measure, measured, wrap_spans};
use crate::link;
use crate::sanitise::{is_clean, sanitise};
use crate::theme::{GlyphTier, TextRole, Theme};
use plasma_tui_core::BlockId;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::borrow::Cow;
use std::collections::HashMap;

/// Prose wraps at this column on wide terminals; code and tables use full width.
pub(crate) const PROSE_WIDTH: u16 = 120;

/// A layout width within a few columns of this keeps prose on one row per paragraph.
pub const UNWRAPPED: u16 = 4_000;

#[derive(Clone, Copy)]
struct Widths {
    viewport: u16,
    prose: u16,
}

fn clean_source(text: &str) -> Cow<'_, str> {
    if is_clean(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(sanitise(text))
    }
}

/// The frozen prefix for one streaming block.
#[derive(Debug)]
struct Frozen {
    /// Byte offset in the sanitised source where the frozen prefix ends.
    boundary: usize,
    /// Exact clean prefix `&text[..boundary]` so appends avoid rescanning it.
    prefix: String,
    width: u16,
    theme: Theme,
    visible: bool,
    lines: Vec<Line<'static>>,
}

impl Frozen {
    fn new(width: u16, theme: Theme, visible: bool) -> Self {
        Self {
            boundary: 0,
            prefix: String::new(),
            width,
            theme,
            visible,
            lines: Vec::new(),
        }
    }
}

fn starts_indented(text: &str) -> bool {
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        if content.trim().is_empty() {
            continue;
        }
        return content.starts_with("  ") || content.starts_with('\t');
    }
    false
}

/// The streaming markdown renderer.
pub struct Markdown {
    highlighter: Highlighter,
    frozen: HashMap<BlockId, Frozen>,
    parses: u64,
}

impl Default for Markdown {
    fn default() -> Self {
        Self::new()
    }
}

impl Markdown {
    pub fn new() -> Self {
        Self {
            highlighter: Highlighter::new(),
            frozen: HashMap::new(),
            parses: 0,
        }
    }

    /// How many markdown segments were parsed. Tests use this to prove the
    /// frozen prefix is not parsed again.
    pub fn parses(&self) -> u64 {
        self.parses
    }

    pub fn highlighter(&self) -> &Highlighter {
        &self.highlighter
    }

    /// Drop the frozen prefix for one block, for example after a revert.
    pub fn forget(&mut self, block: &BlockId) {
        self.frozen.remove(block);
    }

    pub fn clear(&mut self) {
        self.frozen.clear();
    }

    /// Prune frozen streaming prefixes for blocks no longer live.
    pub fn retain(&mut self, mut keep: impl FnMut(&BlockId) -> bool) {
        self.frozen.retain(|id, _| keep(id));
    }

    pub fn frozen_len(&self) -> usize {
        self.frozen.len()
    }

    /// Render one markdown block.
    ///
    /// `closed` means the block can no longer change. `visible` is false only
    /// for a block that is not drawn, which skips highlighting work.
    pub fn render(
        &mut self,
        block: &BlockId,
        text: &str,
        closed: bool,
        width: u16,
        theme: Theme,
        visible: bool,
    ) -> Vec<Line<'static>> {
        let widths = Widths {
            viewport: width,
            prose: if width >= UNWRAPPED - 8 {
                width
            } else {
                width.min(PROSE_WIDTH)
            },
        };
        if closed {
            self.frozen.remove(block);
            let text = clean_source(text);
            return self.parse(block, &text, widths, theme, visible, true);
        }

        // Fast path for pure appends onto an already-frozen clean prefix: avoid
        // rescanning or re-sanitising the prefix.
        if let Some(mut frozen) = self.frozen.remove(block)
            && frozen.width == width
            && frozen.theme == theme
            && (!visible || frozen.visible)
            && frozen.boundary > 0
            && text.len() >= frozen.boundary
            && text.is_char_boundary(frozen.boundary)
            && text.as_bytes()[..frozen.boundary] == *frozen.prefix.as_bytes()
        {
            let rest = clean_source(&text[frozen.boundary..]);
            if !starts_indented(&rest) {
                let advance = stable_boundary(&rest);
                if advance > 0 {
                    let segment = &rest[..advance];
                    let mut seg_lines = self.parse(block, segment, widths, theme, visible, false);
                    trim_trailing_blank(&mut seg_lines);
                    if !frozen.lines.is_empty() && !seg_lines.is_empty() {
                        frozen.lines.push(Line::default());
                    }
                    frozen.lines.extend(seg_lines);
                    frozen.boundary += advance;
                    frozen.prefix.push_str(segment);
                }
                let tail = held_tail(&rest[advance..]);
                let tail_lines = if tail.is_empty() {
                    Vec::new()
                } else {
                    self.parse(block, tail, widths, theme, visible, false)
                };
                let mut lines = Vec::with_capacity(frozen.lines.len() + tail_lines.len() + 1);
                lines.extend(frozen.lines.iter().cloned());
                if !lines.is_empty() && !tail_lines.is_empty() {
                    lines.push(Line::default());
                }
                append_lines(&mut lines, tail_lines);
                self.frozen.insert(block.clone(), frozen);
                trim_trailing_blank(&mut lines);
                return lines;
            }
        }

        let text = clean_source(text);
        let boundary = stable_boundary(&text);
        if boundary == 0 {
            let tail = held_tail(&text);
            return self.parse(block, tail, widths, theme, visible, false);
        }

        let mut frozen = Frozen::new(width, theme, visible);
        let segment = &text[..boundary];
        let mut seg_lines = self.parse(block, segment, widths, theme, visible, false);
        trim_trailing_blank(&mut seg_lines);
        frozen.lines = seg_lines;
        frozen.boundary = boundary;
        frozen.prefix.push_str(segment);

        let tail = held_tail(&text[frozen.boundary..]);
        let tail_lines = if tail.is_empty() {
            Vec::new()
        } else {
            self.parse(block, tail, widths, theme, visible, false)
        };
        // The frozen prefix ends at a blank line, but a parse never emits a
        // leading or trailing gap, so the break the source carries between the
        // prefix and the live tail has to be put back here. Without it the tail
        // sits directly under the last frozen line until the block closes and
        // is parsed in one piece.
        let mut lines = Vec::with_capacity(frozen.lines.len() + tail_lines.len() + 1);
        lines.extend(frozen.lines.iter().cloned());
        if !lines.is_empty() && !tail_lines.is_empty() {
            lines.push(Line::default());
        }
        append_lines(&mut lines, tail_lines);
        self.frozen.insert(block.clone(), frozen);
        trim_trailing_blank(&mut lines);
        lines
    }

    /// Number of leading rendered rows in `text` that lie before
    /// [`committed_boundary`] and will not change as more streaming tokens arrive.
    pub fn committed_prefix_rows(
        &mut self,
        block: &BlockId,
        text: &str,
        width: u16,
        theme: Theme,
    ) -> usize {
        let text = clean_source(text);
        let boundary = committed_boundary(&text);
        if boundary == 0 {
            return 0;
        }
        if let Some(frozen) = self.frozen.get(block)
            && frozen.width == width
            && frozen.theme == theme
            && frozen.boundary == boundary
            && text.is_char_boundary(boundary)
            && text.as_bytes()[..boundary] == *frozen.prefix.as_bytes()
        {
            return frozen.lines.len();
        }
        let widths = Widths {
            viewport: width,
            prose: if width >= UNWRAPPED - 8 {
                width
            } else {
                width.min(PROSE_WIDTH)
            },
        };
        let mut lines = self.parse(block, &text[..boundary], widths, theme, true, false);
        trim_trailing_blank(&mut lines);
        lines.len()
    }

    /// Render a finished tool result without the conversation's prose ruler.
    pub(crate) fn render_full_width(
        &mut self,
        block: &BlockId,
        text: &str,
        width: u16,
        theme: Theme,
        visible: bool,
    ) -> Vec<Line<'static>> {
        self.frozen.remove(block);
        self.parse(
            block,
            &clean_source(text),
            Widths {
                viewport: width,
                prose: width,
            },
            theme,
            visible,
            true,
        )
    }

    fn parse(
        &mut self,
        block: &BlockId,
        text: &str,
        widths: Widths,
        theme: Theme,
        visible: bool,
        final_text: bool,
    ) -> Vec<Line<'static>> {
        self.parses = self.parses.saturating_add(1);
        let mut options = Options::empty();
        options.insert(Options::ENABLE_TABLES);
        options.insert(Options::ENABLE_STRIKETHROUGH);
        options.insert(Options::ENABLE_TASKLISTS);
        options.insert(Options::ENABLE_SMART_PUNCTUATION);
        options.insert(Options::ENABLE_GFM);
        let mut emitter = Emitter {
            theme,
            width: widths.viewport,
            prose_width: widths.prose,
            block,
            highlighter: &mut self.highlighter,
            highlight: visible,
            source: text,
            final_text,
            code_start: 0,
            code_indented: false,
            raw: Vec::new(),
            inline: Vec::new(),
            prefix: Vec::new(),
            modifiers: Modifier::empty(),
            strong: 0,
            heading_bold: false,
            links: Vec::new(),
            containers: Vec::new(),
            quote: 0,
            callout: None,
            quote_fresh: false,
            code: None,
            table: None,
        };
        for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
            emitter.event(event, range);
        }
        emitter.finish()
    }
}

enum Raw {
    /// Prose with a lead (list marker, quote bar) on its first line and a
    /// hang (blank under the marker, the bar again) on the lines after.
    Wrap {
        lead: Vec<Span<'static>>,
        hang: Vec<Span<'static>>,
        spans: Vec<Span<'static>>,
    },
    Fixed(Vec<Line<'static>>),
    Blank,
    Rule,
    Heading {
        spans: Vec<Span<'static>>,
        heavy: bool,
    },
    CalloutTop(Callout),
    /// The space between paragraphs inside a callout: the bar alone.
    CalloutGap(Callout),
    CalloutBottom(Callout),
}

/// A quote that opens with a kind (`> [!NOTE]` or `> **Note**`), drawn as a box.
#[derive(Debug, Clone, Copy)]
struct Callout {
    label: &'static str,
    role: TextRole,
}

impl Callout {
    fn of(kind: BlockQuoteKind) -> Self {
        let (label, role) = match kind {
            BlockQuoteKind::Note => ("note", TextRole::Info),
            BlockQuoteKind::Tip => ("tip", TextRole::Info),
            BlockQuoteKind::Important => ("important", TextRole::Info),
            BlockQuoteKind::Warning => ("warning", TextRole::FeedbackWarning),
            BlockQuoteKind::Caution => ("caution", TextRole::FeedbackError),
        };
        Self { label, role }
    }

    fn named(text: &str) -> Option<Self> {
        let kind = match text
            .trim()
            .trim_end_matches(':')
            .to_ascii_lowercase()
            .as_str()
        {
            "note" => BlockQuoteKind::Note,
            "tip" => BlockQuoteKind::Tip,
            "important" => BlockQuoteKind::Important,
            "warning" => BlockQuoteKind::Warning,
            "caution" => BlockQuoteKind::Caution,
            _ => return None,
        };
        Some(Self::of(kind))
    }
}

#[derive(Debug)]
enum Container {
    Quote,
    List {
        ordered: bool,
        next: u64,
        /// True from `Tag::Item` until the item's first content line emits its marker.
        marker_pending: bool,
        /// Display width of the current item's marker (used for hanging lines).
        marker_width: usize,
    },
}

#[derive(Debug)]
struct TableState {
    alignments: Vec<Alignment>,
    rows: Vec<Vec<Vec<Span<'static>>>>,
    header_rows: usize,
    current: Vec<Vec<Span<'static>>>,
}

struct Emitter<'a> {
    theme: Theme,
    width: u16,
    prose_width: u16,
    block: &'a BlockId,
    highlighter: &'a mut Highlighter,
    highlight: bool,
    raw: Vec<Raw>,
    inline: Vec<Span<'static>>,
    prefix: Vec<Span<'static>>,
    modifiers: Modifier,
    strong: usize,
    heading_bold: bool,
    /// Stack of open links/images `(url, inline_start)` so nested `[![img](a)](b)` preserves outer URL.
    links: Vec<(String, usize)>,
    containers: Vec<Container>,
    quote: usize,
    callout: Option<Callout>,
    /// The outermost quote has started and nothing in it was emitted yet.
    quote_fresh: bool,
    code: Option<(Option<String>, String)>,
    code_start: usize,
    code_indented: bool,
    source: &'a str,
    final_text: bool,
    table: Option<TableState>,
}

impl Emitter<'_> {
    fn event(&mut self, event: Event<'_>, range: std::ops::Range<usize>) {
        match event {
            Event::Start(tag) => self.start(tag, &range),
            Event::End(tag) => self.end(tag, &range),
            Event::Text(text) => {
                if let Some((_, code)) = &mut self.code {
                    code.push_str(&text);
                    return;
                }
                self.push_text(&text);
            }
            Event::Code(text) => {
                let mut style = self
                    .theme
                    .style(TextRole::InlineCode)
                    .add_modifier(self.inline_modifiers());
                if !self.links.is_empty() {
                    let link_style = self.theme.style(TextRole::Link);
                    if let Some(fg) = link_style.fg {
                        style = style.fg(fg);
                    }
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                let clean = if is_clean(&text) {
                    text.into_string()
                } else {
                    sanitise(&text)
                };
                let clean = if clean.contains('\t') {
                    clean.replace('\t', " ")
                } else {
                    clean
                };
                self.inline.push(Span::styled(clean, style));
            }
            Event::SoftBreak => {
                self.inline.push(Span::raw(" ".to_string()));
            }
            Event::HardBreak => {
                if self.table.is_some() {
                    self.inline.push(Span::raw("\n".to_string()));
                } else {
                    self.flush();
                    self.prefix = self.build_prefix(false);
                }
            }
            Event::Rule => {
                self.flush();
                self.raw.push(Raw::Rule);
                self.push_gap();
            }
            Event::TaskListMarker(checked) => {
                let role = if checked {
                    TextRole::Done
                } else {
                    TextRole::Faint
                };
                let glyph = format!("{} ", self.theme.checkbox(checked));
                let width = measure(&glyph);
                if let Some(Container::List { marker_width, .. }) = self
                    .containers
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, Container::List { .. }))
                {
                    *marker_width = width;
                }
                let mark = Span::styled(glyph, self.theme.style(role));
                if self.has_list()
                    && let Some(last) = self.prefix.last_mut()
                {
                    *last = mark;
                } else {
                    self.prefix.push(mark);
                }
            }
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.push_text(&text);
            }
            Event::InlineHtml(raw) => {
                if is_html_break(&raw) {
                    if self.table.is_some() {
                        self.inline.push(Span::raw("\n".to_string()));
                    } else {
                        self.flush();
                        self.prefix = self.build_prefix(false);
                    }
                } else if is_literal_angle_token(&raw) {
                    self.push_text(&raw);
                }
            }
            Event::Html(raw) => {
                if is_html_break(&raw) {
                    if self.table.is_some() {
                        self.inline.push(Span::raw("\n".to_string()));
                    } else {
                        self.flush();
                        self.prefix = self.build_prefix(false);
                    }
                }
            }
            Event::FootnoteReference(label) => {
                self.push_text(&format!("[{label}]"));
            }
        }
    }

    fn inline_modifiers(&self) -> Modifier {
        let mut mods = self.modifiers;
        if self.strong > 0 || self.heading_bold {
            mods |= Modifier::BOLD;
        }
        mods
    }

    fn has_list(&self) -> bool {
        self.containers
            .iter()
            .any(|c| matches!(c, Container::List { .. }))
    }

    fn build_prefix(&self, emit_marker: bool) -> Vec<Span<'static>> {
        let last_list = self
            .containers
            .iter()
            .rposition(|c| matches!(c, Container::List { .. }));
        let mut spans = Vec::new();
        let mut quote_depth = 0usize;
        for (index, container) in self.containers.iter().enumerate() {
            match container {
                Container::Quote => {
                    spans.push(self.bar(quote_depth == 0));
                    quote_depth += 1;
                }
                Container::List {
                    ordered,
                    next,
                    marker_pending,
                    marker_width,
                } => {
                    if emit_marker && *marker_pending && last_list == Some(index) {
                        let marker = if *ordered {
                            format!("{next}. ")
                        } else {
                            format!("{} ", self.theme.bullet())
                        };
                        spans.push(Span::styled(marker, self.theme.style(TextRole::Faint)));
                    } else {
                        spans.push(Span::raw(" ".repeat(*marker_width)));
                    }
                }
            }
        }
        spans
    }

    fn consume_list_markers(&mut self) {
        for container in &mut self.containers {
            if let Container::List { marker_pending, .. } = container {
                *marker_pending = false;
            }
        }
    }

    fn push_gap(&mut self) {
        match self.callout {
            Some(callout) if self.quote > 0 => self.raw.push(Raw::CalloutGap(callout)),
            _ => self.raw.push(Raw::Blank),
        }
    }

    fn wrap_fixed_block(&mut self, lines: Vec<Line<'static>>) -> Vec<Line<'static>> {
        if self.containers.is_empty() {
            return lines;
        }
        let lead = self.build_prefix(true);
        self.consume_list_markers();
        let hang = self.build_prefix(false);
        lines
            .into_iter()
            .enumerate()
            .map(|(index, line)| {
                let mut spans = if index == 0 {
                    lead.clone()
                } else {
                    hang.clone()
                };
                spans.extend(line.spans);
                Line::from(spans).style(line.style)
            })
            .collect()
    }

    fn container_prefix_width(&self) -> u16 {
        let cols: usize = self
            .build_prefix(false)
            .iter()
            .map(|span| measure(span.content.as_ref()))
            .sum();
        u16::try_from(cols).unwrap_or(u16::MAX)
    }

    fn start(&mut self, tag: Tag<'_>, range: &std::ops::Range<usize>) {
        match tag {
            Tag::Paragraph => {
                self.prefix = self.build_prefix(true);
            }
            Tag::Heading { .. } => {
                self.flush();
                self.prefix = self.build_prefix(true);
                self.heading_bold = true;
            }
            Tag::BlockQuote(kind) => {
                self.flush();
                if self.quote == 0 {
                    self.callout = kind.map(Callout::of);
                    self.quote_fresh = self.callout.is_none();
                    if let Some(callout) = self.callout {
                        self.raw.push(Raw::CalloutTop(callout));
                    }
                }
                self.quote = self.quote.saturating_add(1);
                self.containers.push(Container::Quote);
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.code_indented = matches!(kind, CodeBlockKind::Indented);
                let language = match kind {
                    CodeBlockKind::Fenced(info) => Some(info.to_string()),
                    CodeBlockKind::Indented => None,
                };
                self.code_start = range.start;
                self.code = Some((language, String::new()));
            }
            Tag::List(start) => {
                self.flush();
                let ordered = start.is_some();
                let next = start.unwrap_or(1);
                let marker_width = if ordered {
                    measure(&format!("{next}. "))
                } else {
                    measure(&format!("{} ", self.theme.bullet()))
                };
                self.containers.push(Container::List {
                    ordered,
                    next,
                    marker_pending: false,
                    marker_width,
                });
            }
            Tag::Item => {
                self.flush();
                let bullet = self.theme.bullet();
                if let Some(Container::List {
                    ordered,
                    next,
                    marker_pending,
                    marker_width,
                }) = self
                    .containers
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, Container::List { .. }))
                {
                    *marker_pending = true;
                    *marker_width = if *ordered {
                        measure(&format!("{next}. "))
                    } else {
                        measure(&format!("{bullet} "))
                    };
                }
                self.prefix = self.build_prefix(true);
            }
            Tag::Table(alignments) => {
                self.flush();
                self.table = Some(TableState {
                    alignments,
                    rows: Vec::new(),
                    header_rows: 0,
                    current: Vec::new(),
                });
            }
            Tag::TableHead => {
                if let Some(table) = &mut self.table {
                    table.current.clear();
                }
            }
            Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.current.clear();
                }
            }
            Tag::TableCell => {
                self.inline.clear();
            }
            Tag::Emphasis => self.modifiers.insert(Modifier::ITALIC),
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.modifiers.insert(Modifier::CROSSED_OUT),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.modifiers.insert(Modifier::UNDERLINED);
                self.links
                    .push((sanitise(&dest_url).replace('\t', " "), self.inline.len()));
            }
            Tag::HtmlBlock
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd, range: &std::ops::Range<usize>) {
        match tag {
            TagEnd::Paragraph => {
                self.flush();
                self.push_gap();
            }
            TagEnd::Heading(level) => {
                if self.containers.is_empty()
                    && matches!(level, HeadingLevel::H1 | HeadingLevel::H2)
                {
                    self.prefix.clear();
                    self.raw.push(Raw::Heading {
                        spans: std::mem::take(&mut self.inline),
                        heavy: level == HeadingLevel::H1,
                    });
                } else {
                    self.flush();
                }
                self.heading_bold = false;
                self.push_gap();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                if let Some(pos) = self
                    .containers
                    .iter()
                    .rposition(|c| matches!(c, Container::Quote))
                {
                    self.containers.remove(pos);
                }
                self.quote = self.quote.saturating_sub(1);
                if self.quote == 0 {
                    self.quote_fresh = false;
                    if let Some(callout) = self.callout.take() {
                        while matches!(self.raw.last(), Some(Raw::CalloutGap(_) | Raw::Blank)) {
                            self.raw.pop();
                        }
                        self.raw.push(Raw::CalloutBottom(callout));
                    }
                }
                self.push_gap();
            }
            TagEnd::CodeBlock => {
                if let Some((language, code)) = self.code.take() {
                    let closed = self.code_indented
                        || fence_closed(&self.source[self.code_start..range.end]);
                    let code = code.strip_suffix('\n').unwrap_or(&code).to_string();
                    let source = &self.source[self.code_start..range.end];
                    let block_width = self
                        .width
                        .saturating_sub(self.container_prefix_width())
                        .max(1);
                    if language.as_deref() == Some("ui")
                        && (self.final_text
                            || source.ends_with('\n')
                            || self.source[range.end..].starts_with('\n')
                            || self.source[range.end..].starts_with("\r\n"))
                        && ui_fence_closed(source)
                        && let Some(lines) = crate::cards::fence(&code, block_width, self.theme)
                    {
                        let lines = self.wrap_fixed_block(lines);
                        self.raw.push(Raw::Fixed(lines));
                        self.push_gap();
                        return;
                    }
                    let lines = if code.is_empty() {
                        Vec::new()
                    } else {
                        self.highlighter.highlight(
                            crate::highlight::Code {
                                block: self.block,
                                fence: self.code_start,
                                language: language.as_deref(),
                                text: &code,
                            },
                            block_width.saturating_sub(2),
                            self.theme,
                            self.highlight && closed,
                        )
                    };
                    let lines = self.wrap_fixed_block(panel(
                        lines,
                        language.as_deref(),
                        block_width,
                        self.theme,
                    ));
                    self.raw.push(Raw::Fixed(lines));
                    self.push_gap();
                }
            }
            TagEnd::List(_) => {
                self.flush();
                if let Some(pos) = self
                    .containers
                    .iter()
                    .rposition(|c| matches!(c, Container::List { .. }))
                {
                    self.containers.remove(pos);
                }
                if !self.has_list() {
                    self.push_gap();
                }
            }
            TagEnd::Item => {
                self.flush();
                if let Some(Container::List {
                    ordered,
                    next,
                    marker_pending,
                    ..
                }) = self
                    .containers
                    .iter_mut()
                    .rev()
                    .find(|c| matches!(c, Container::List { .. }))
                {
                    *marker_pending = false;
                    if *ordered {
                        *next = next.saturating_add(1);
                    }
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.render_table(table);
                    self.push_gap();
                }
            }
            TagEnd::TableHead => {
                if let Some(table) = &mut self.table {
                    if !table.current.is_empty() {
                        table.rows.push(std::mem::take(&mut table.current));
                    }
                    table.header_rows = table.rows.len().max(1);
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = &mut self.table
                    && !table.current.is_empty()
                {
                    table.rows.push(std::mem::take(&mut table.current));
                }
            }
            TagEnd::TableCell => {
                let mut cell = std::mem::take(&mut self.inline);
                for span in &mut cell {
                    if span.content.contains('\t') {
                        span.content = expand_tabs(&span.content).into();
                    }
                }
                trim_cell_spans(&mut cell);
                if let Some(table) = &mut self.table {
                    table.current.push(cell);
                }
            }
            TagEnd::Emphasis => self.modifiers.remove(Modifier::ITALIC),
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.modifiers.remove(Modifier::CROSSED_OUT),
            TagEnd::Superscript | TagEnd::Subscript => {}
            TagEnd::Link | TagEnd::Image => {
                if let Some((url, start)) = self.links.pop() {
                    if self.links.is_empty() {
                        self.modifiers.remove(Modifier::UNDERLINED);
                    }
                    self.close_link(&url, start);
                } else {
                    self.modifiers.remove(Modifier::UNDERLINED);
                }
            }
            TagEnd::HtmlBlock
            | TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => {}
        }
    }

    fn push_text(&mut self, text: &str) {
        let text = if is_clean(text) {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(sanitise(text))
        };
        if !self.links.is_empty() {
            self.push_plain(&text);
            return;
        }
        let mut rest = text.as_ref();
        while let Some(at) = [rest.find("https://"), rest.find("http://")]
            .into_iter()
            .flatten()
            .min()
        {
            let (before, tail) = rest.split_at(at);
            let end = tail
                .find(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '`'))
                .unwrap_or(tail.len());
            let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
            self.push_plain(before);
            if link::clickable(url) {
                let style = self
                    .theme
                    .style(TextRole::Link)
                    .add_modifier(self.inline_modifiers());
                let content = if self.theme.links() {
                    link::mark(url, url)
                } else {
                    url.to_owned()
                };
                self.inline.push(Span::styled(content, style));
            } else {
                self.push_plain(url);
            }
            rest = &tail[url.len()..];
        }
        self.push_plain(rest);
    }

    fn push_plain(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let text: Cow<'_, str> = if self.table.is_none() && text.contains('\t') {
            Cow::Owned(text.replace('\t', " "))
        } else {
            Cow::Borrowed(text)
        };
        let role = if !self.links.is_empty() {
            TextRole::Link
        } else if self.strong > 0 {
            TextRole::ProseStrong
        } else {
            TextRole::Primary
        };
        let style = self.theme.style(role).add_modifier(self.inline_modifiers());
        let floor = self.links.last().map_or(0, |(_, start)| *start);
        if self.inline.len() > floor
            && let Some(last) = self.inline.last_mut()
            && last.style == style
            && !link::marked(&last.content)
        {
            last.content.to_mut().push_str(&text);
            return;
        }
        self.inline.push(Span::styled(text.into_owned(), style));
    }

    /// Make a link's text clickable where the terminal allows it, and show
    /// where it goes: the host beside clickable text, the full URL otherwise.
    fn close_link(&mut self, url: &str, start: usize) {
        if url.is_empty() || url == "#" {
            return;
        }
        let start = start.min(self.inline.len());
        let text: String = self.inline[start..]
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        let clickable = self.theme.links() && link::clickable(url);
        if clickable {
            for span in &mut self.inline[start..] {
                span.content = link::mark(&span.content, url).into();
            }
        }
        if text.trim() == url {
            return;
        }
        let shown = if clickable { link::host(url) } else { url };
        self.inline.push(Span::styled(
            format!(" ({shown})"),
            self.theme.style(TextRole::Faint),
        ));
    }

    /// The quote bar, in the callout's colour on the outermost bar of a callout.
    fn bar(&self, outer: bool) -> Span<'static> {
        let role = if outer {
            self.callout.map_or(TextRole::Faint, |callout| callout.role)
        } else {
            TextRole::Faint
        };
        Span::styled(format!("{} ", self.theme.pipe()), self.theme.style(role))
    }

    /// A plain quote whose first words are `**Note**` (or Tip, Warning, …)
    /// becomes a callout: the label moves into the box's top edge.
    fn open_named_callout(&mut self) {
        self.quote_fresh = false;
        let Some(first) = self.inline.first() else {
            return;
        };
        if !first.style.add_modifier.contains(Modifier::BOLD) {
            return;
        }
        let Some(callout) = Callout::named(&first.content) else {
            return;
        };
        self.inline.remove(0);
        if let Some(next) = self.inline.first_mut() {
            let trimmed = next.content.trim_start_matches([':', ' ']).to_string();
            next.content = trimmed.into();
        }
        self.callout = Some(callout);
        self.raw.push(Raw::CalloutTop(callout));
        let bar = format!("{} ", self.theme.pipe());
        if let Some(span) = self.prefix.iter_mut().find(|span| span.content == bar) {
            span.style = self.theme.style(callout.role);
        }
    }

    fn flush(&mut self) {
        if self.quote_fresh && self.quote > 0 && !self.inline.is_empty() {
            self.open_named_callout();
        }
        if self.inline.is_empty() {
            self.prefix.clear();
            return;
        }
        let lead = std::mem::take(&mut self.prefix);
        self.consume_list_markers();
        let bar = format!("{} ", self.theme.pipe());
        let hang = lead
            .iter()
            .map(|span| {
                if span.content.as_ref() == bar {
                    return span.clone();
                }
                Span::raw(" ".repeat(measure(span.content.as_ref())))
            })
            .collect();
        self.raw.push(Raw::Wrap {
            lead,
            hang,
            spans: std::mem::take(&mut self.inline),
        });
    }

    fn render_table(&mut self, table: TableState) {
        if table.rows.is_empty() {
            return;
        }
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let block_width = self
            .width
            .saturating_sub(self.container_prefix_width())
            .max(1);
        let available = usize::from(block_width);
        let pad = usize::from(available > columns * 4);
        let chrome = 1 + columns * (1 + 2 * pad);
        let budget = available.saturating_sub(chrome);
        let mut widths: Vec<usize> = (0..columns)
            .map(|column| {
                table
                    .rows
                    .iter()
                    .map(|row| row.get(column).map_or(0, |cell| cell_width(cell)))
                    .max()
                    .unwrap_or(0)
                    .max(1)
            })
            .collect();
        // Protect narrow label/value columns while shrinking long prose columns first.
        for floor in [12usize, 3usize, 1usize] {
            while widths.iter().sum::<usize>() > budget && widths.iter().any(|w| *w > floor) {
                if let Some(widest) = widths
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, w)| **w)
                    .map(|(index, _)| index)
                {
                    widths[widest] = widths[widest].saturating_sub(1);
                }
            }
        }
        let border_style = self.theme.style(TextRole::Faint);
        let (tl, tm, tr, ml, mm, mr, bl, bm, br, v) = match self.theme.glyph_tier() {
            GlyphTier::Blocks => ("╭", "┬", "╮", "├", "┼", "┤", "╰", "┴", "╯", "│"),
            GlyphTier::Ascii => ("+", "+", "+", "+", "+", "+", "+", "+", "+", "|"),
        };
        let border_line = |left: &str, mid: &str, right: &str| {
            let inner = widths
                .iter()
                .map(|w| {
                    let cells = u16::try_from(w + 2 * pad).unwrap_or(u16::MAX);
                    self.theme.rule(cells)
                })
                .collect::<Vec<_>>()
                .join(mid);
            clip_line(
                Line::from(Span::styled(format!("{left}{inner}{right}"), border_style)),
                block_width,
                self.theme,
            )
        };
        let rendered_rows: Vec<(bool, Vec<Vec<Line<'static>>>)> = table
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let header = index < table.header_rows;
                let cells = (0..columns)
                    .map(|column| {
                        let cell_spans = row.get(column).map_or(&[][..], Vec::as_slice);
                        wrap_cell_spans(cell_spans, widths[column], header, block_width, self.theme)
                    })
                    .collect();
                (header, cells)
            })
            .collect();
        let side_pad = " ".repeat(pad);
        let mut lines: Vec<Line<'static>> = Vec::new();
        lines.push(border_line(tl, tm, tr));
        for (index, (header, cells)) in rendered_rows.iter().enumerate() {
            let height = cells.iter().map(Vec::len).max().unwrap_or(1);
            for line_index in 0..height {
                let mut spans = vec![Span::styled(v, border_style)];
                for (column, cell) in cells.iter().enumerate() {
                    if !side_pad.is_empty() {
                        spans.push(Span::raw(side_pad.clone()));
                    }
                    let line = cell.get(line_index);
                    let used = line.map_or(0, measured).min(widths[column]);
                    let padding = widths[column].saturating_sub(used);
                    let alignment = table
                        .alignments
                        .get(column)
                        .copied()
                        .unwrap_or(Alignment::None);
                    let (lead, trail) = match alignment {
                        Alignment::Right => (padding, 0),
                        Alignment::Center => (padding / 2, padding - padding / 2),
                        Alignment::None | Alignment::Left => (0, padding),
                    };
                    if lead > 0 {
                        spans.push(Span::raw(" ".repeat(lead)));
                    }
                    if let Some(line) = line {
                        spans.extend(line.spans.clone());
                    }
                    if trail > 0 {
                        spans.push(Span::raw(" ".repeat(trail)));
                    }
                    if !side_pad.is_empty() {
                        spans.push(Span::raw(side_pad.clone()));
                    }
                    spans.push(Span::styled(v, border_style));
                }
                lines.push(clip_line(Line::from(spans), block_width, self.theme));
            }
            if index + 1 < rendered_rows.len() && *header && index + 1 == table.header_rows {
                lines.push(border_line(ml, mm, mr));
            }
        }
        lines.push(border_line(bl, bm, br));
        let lines = self.wrap_fixed_block(lines);
        self.raw.push(Raw::Fixed(lines));
    }

    fn finish(self) -> Vec<Line<'static>> {
        let prose = self.prose_width;
        let mut lines: Vec<Line<'static>> = Vec::new();
        // Gaps collapse to one and never lead or trail; rows of a code panel
        // or a table are kept whole even where they are only spaces.
        let mut gap = true;
        let mut kept = 0;
        for raw in self.raw {
            let fixed = matches!(raw, Raw::Fixed(_));
            let produced = match raw {
                Raw::Wrap { lead, hang, spans } => hanging(lead, hang, &spans, prose),
                Raw::Fixed(lines) => lines,
                Raw::Blank => vec![Line::default()],
                Raw::Rule => vec![Line::from(Span::styled(
                    self.theme.rule(prose),
                    self.theme.style(TextRole::Faint),
                ))],
                Raw::Heading { spans, heavy } => heading(spans, heavy, prose, self.theme),
                Raw::CalloutTop(callout) => vec![callout_top(callout, prose, self.theme)],
                Raw::CalloutGap(callout) => vec![Line::from(Span::styled(
                    self.theme.pipe(),
                    self.theme.style(callout.role),
                ))],
                Raw::CalloutBottom(callout) => {
                    let [_, _, corner, _] = self.theme.corners();
                    vec![Line::from(Span::styled(
                        format!("{corner}{}", self.theme.rule(prose.saturating_sub(1))),
                        self.theme.style(callout.role),
                    ))]
                }
            };
            for line in produced {
                if !fixed && blank(&line) {
                    if !gap {
                        gap = true;
                        lines.push(line);
                    }
                    continue;
                }
                gap = false;
                lines.push(line);
                kept = lines.len();
            }
        }
        lines.truncate(kept);
        lines
    }
}

/// A code block on the code surface: a top row with the language at its
/// right, the code one column in from either edge, and a closing row. With
/// no background to draw (mono), a faint bar marks the block instead.
fn panel(
    lines: Vec<Line<'static>>,
    language: Option<&str>,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let Some(color) = theme.style(TextRole::InlineCode).bg else {
        let bar = Span::styled(format!("{} ", theme.pipe()), theme.style(TextRole::Faint));
        if lines.is_empty() {
            return vec![clip_line(Line::from(bar), width, theme)];
        }
        return lines
            .into_iter()
            .map(|line| {
                let mut spans = vec![bar.clone()];
                spans.extend(line.spans);
                clip_line(Line::from(spans), width, theme)
            })
            .collect();
    };
    let total = usize::from(width);
    let longest = lines.iter().map(measured).max().unwrap_or(0);
    let inner = longest
        .max(usize::from(width.min(PROSE_WIDTH)).saturating_sub(2))
        .min(total.saturating_sub(2));
    let row = |spans: Vec<Span<'static>>| {
        let clipped = if inner == 0 {
            Vec::new()
        } else if spans
            .iter()
            .map(|span| measure(span.content.as_ref()))
            .sum::<usize>()
            > inner
        {
            clip_line(
                Line::from(spans),
                u16::try_from(inner).unwrap_or(u16::MAX),
                theme,
            )
            .spans
        } else {
            spans
        };
        let used: usize = clipped
            .iter()
            .map(|span| measure(span.content.as_ref()))
            .sum();
        let mut out = vec![Span::styled(" ", Style::default().bg(color))];
        out.extend(
            clipped
                .into_iter()
                .map(|span| Span::styled(span.content, span.style.bg(color))),
        );
        out.push(Span::styled(
            " ".repeat(inner.saturating_sub(used) + 1),
            Style::default().bg(color),
        ));
        clip_line(Line::from(out), width, theme)
    };
    let label = language
        .map(|language| {
            sanitise(language.split_whitespace().next().unwrap_or_default()).replace('\t', " ")
        })
        .filter(|language| !language.is_empty() && inner > 0);
    let mut out = Vec::with_capacity(lines.len() + usize::from(label.is_some()));
    if let Some(label) = label {
        let pad = inner.saturating_sub(measure(&label));
        out.push(row(vec![
            Span::raw(" ".repeat(pad)),
            Span::styled(label, theme.style(TextRole::Faint)),
        ]));
    }
    if lines.is_empty() {
        out.push(row(Vec::new()));
    } else {
        out.extend(lines.into_iter().map(|line| row(line.spans)));
    }
    out
}

fn callout_top(callout: Callout, width: u16, theme: Theme) -> Line<'static> {
    let [corner, _, _, _] = theme.corners();
    let style = theme.style(callout.role);
    let used = measure(corner) + 2 + measure(callout.label) + 1;
    let rest = u16::try_from(usize::from(width).saturating_sub(used)).unwrap_or(0);
    crate::layout::clip_line(
        Line::from(vec![
            Span::styled(format!("{corner}{} ", theme.rule(1)), style),
            Span::styled(callout.label, style.add_modifier(Modifier::BOLD)),
            Span::styled(format!(" {}", theme.rule(rest)), style),
        ]),
        width,
        theme,
    )
}

fn hanging(
    lead: Vec<Span<'static>>,
    hang: Vec<Span<'static>>,
    spans: &[Span<'static>],
    width: u16,
) -> Vec<Line<'static>> {
    let indent: usize = hang.iter().map(|span| measure(span.content.as_ref())).sum();
    let body = u16::try_from(usize::from(width).saturating_sub(indent).max(1)).unwrap_or(width);
    let wrapped = wrap_spans(spans, body);
    if wrapped.is_empty() {
        return vec![Line::from(lead)];
    }
    let mut lead = Some(lead);
    wrapped
        .into_iter()
        .map(|line| {
            let mut out = lead.take().unwrap_or_else(|| hang.clone());
            out.extend(line.spans);
            Line::from(out)
        })
        .collect()
}

/// A top-level heading, left-aligned on the prose rail with a trailing rule.
/// A title too long for one line wraps left-aligned and ends with a rule.
fn heading(spans: Vec<Span<'static>>, heavy: bool, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let rule = |cells: usize| {
        let cells = u16::try_from(cells).unwrap_or(u16::MAX);
        let text = if heavy {
            theme.heavy_rule(cells)
        } else {
            theme.rule(cells)
        };
        Span::styled(text, theme.style(TextRole::Faint))
    };
    let total = usize::from(width);
    let title: usize = spans
        .iter()
        .map(|span| measure(span.content.as_ref()))
        .sum();
    if title + 4 <= total {
        let tail = total - title - 1;
        let mut line = spans;
        line.push(Span::raw(" "));
        line.push(rule(tail));
        return vec![Line::from(line)];
    }
    let mut lines = wrap_spans(&spans, width);
    lines.push(Line::from(rule(total)));
    lines
}

fn trim_cell_spans(spans: &mut Vec<Span<'static>>) {
    while let Some(first) = spans.first_mut() {
        let trimmed = first.content.trim_start_matches([' ', '\t']);
        if trimmed.is_empty() {
            spans.remove(0);
        } else {
            if trimmed.len() != first.content.len() {
                first.content = trimmed.to_string().into();
            }
            break;
        }
    }
    while let Some(last) = spans.last_mut() {
        let trimmed = last.content.trim_end_matches([' ', '\t']);
        if trimmed.is_empty() {
            spans.pop();
        } else {
            if trimmed.len() != last.content.len() {
                last.content = trimmed.to_string().into();
            }
            break;
        }
    }
}

fn cell_width(spans: &[Span<'static>]) -> usize {
    let mut best = 0usize;
    let mut current = 0usize;
    for span in spans {
        for (index, part) in span.content.split('\n').enumerate() {
            if index > 0 {
                best = best.max(current);
                current = 0;
            }
            current = current.saturating_add(measure(part));
        }
    }
    best.max(current)
}

fn wrap_cell_spans(
    spans: &[Span<'static>],
    width: usize,
    header: bool,
    total: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let width = u16::try_from(width.max(1)).unwrap_or(total.max(1));
    let styled: Vec<Span<'static>> = if header {
        spans
            .iter()
            .map(|span| {
                Span::styled(
                    span.content.clone(),
                    span.style.add_modifier(Modifier::BOLD),
                )
            })
            .collect()
    } else {
        spans.to_vec()
    };
    let mut lines = wrap_spans(&styled, width);
    for line in &mut lines {
        *line = clip_line(std::mem::take(line), width, theme);
    }
    lines
}

fn is_html_break(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(inner) = trimmed.strip_prefix('<').and_then(|s| s.strip_suffix('>')) else {
        return false;
    };
    let inner = inner.trim().trim_end_matches('/').trim();
    inner.eq_ignore_ascii_case("br")
}

/// Keep non-HTML angle-bracket tokens like `<String>` or `<path>` visible in prose
/// instead of silently dropping them as inline HTML.
fn is_literal_angle_token(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(inner) = trimmed.strip_prefix('<').and_then(|s| s.strip_suffix('>')) else {
        return false;
    };
    if inner.is_empty() || inner.starts_with(['/', '!', '?']) {
        return false;
    }
    let tag = inner
        .split(|ch: char| ch.is_whitespace() || ch == '/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    !matches!(
        tag.as_str(),
        "a" | "abbr"
            | "article"
            | "aside"
            | "b"
            | "blockquote"
            | "br"
            | "code"
            | "dd"
            | "del"
            | "details"
            | "div"
            | "dl"
            | "dt"
            | "em"
            | "figcaption"
            | "figure"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "i"
            | "img"
            | "input"
            | "ins"
            | "kbd"
            | "li"
            | "main"
            | "mark"
            | "nav"
            | "ol"
            | "p"
            | "picture"
            | "pre"
            | "q"
            | "rp"
            | "rt"
            | "ruby"
            | "s"
            | "samp"
            | "section"
            | "small"
            | "source"
            | "span"
            | "strong"
            | "style"
            | "sub"
            | "summary"
            | "sup"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "u"
            | "ul"
            | "var"
    )
}

fn strip_quote_markers(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix('>') else {
            return trimmed;
        };
        line = rest.strip_prefix(' ').unwrap_or(rest);
    }
}

fn parse_fence_open(trimmed: &str) -> Option<(u8, usize)> {
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|byte| *byte == first).count();
    if count < 3 {
        return None;
    }
    if first == b'`' && trimmed[count..].contains('`') {
        return None;
    }
    Some((first, count))
}

fn is_fence_close(trimmed: &str, ch: u8, count: usize) -> bool {
    let run = trimmed.bytes().take_while(|byte| *byte == ch).count();
    run >= count && trimmed[run..].trim().is_empty()
}

fn update_fence_state(fence: &mut Option<(u8, usize)>, trimmed: &str) {
    match *fence {
        Some((ch, count)) => {
            if is_fence_close(trimmed, ch, count) {
                *fence = None;
            }
        }
        None => {
            *fence = parse_fence_open(trimmed);
        }
    }
}

/// Whether a code block's source range ended with its closing fence.
fn fence_closed(source: &str) -> bool {
    let mut lines = source
        .lines()
        .map(strip_quote_markers)
        .filter(|line| !line.is_empty());
    let Some(open) = lines.next() else {
        return false;
    };
    let Some((ch, count)) = parse_fence_open(open) else {
        return false;
    };
    lines
        .next_back()
        .is_some_and(|line| is_fence_close(line, ch, count))
}

fn ui_fence_closed(source: &str) -> bool {
    let mut lines = source.lines().map(strip_quote_markers);
    let Some(open) = lines.next() else {
        return false;
    };
    let count = open.bytes().take_while(|byte| *byte == b'`').count();
    count >= 3
        && lines.next_back().is_some_and(|line| {
            let line = line.trim();
            line.len() >= count && line.bytes().all(|byte| byte == b'`')
        })
}

/// The last paragraph break outside a code fence that is already followed by a
/// non-indented non-empty line, guaranteeing preceding paragraphs will not be
/// pulled into a later list item or block continuation.
pub fn committed_boundary(text: &str) -> usize {
    let mut fence = None;
    let mut last = 0usize;
    let mut offset = 0usize;
    let mut pending = None;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        update_fence_state(&mut fence, strip_quote_markers(content));
        offset = offset.saturating_add(line.len());
        if content.trim().is_empty() {
            if fence.is_none() {
                pending = Some(offset);
            }
        } else if let Some(pos) = pending.take()
            && !content.starts_with("  ")
            && !content.starts_with('\t')
        {
            last = pos;
        }
    }
    last
}

/// The last paragraph break outside a code fence that is not followed by an
/// indented continuation line (such as a second paragraph inside a list item).
fn stable_boundary(text: &str) -> usize {
    let mut fence = None;
    let mut last = 0usize;
    let mut offset = 0usize;
    let mut pending = None;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        update_fence_state(&mut fence, strip_quote_markers(content));
        offset = offset.saturating_add(line.len());
        if content.trim().is_empty() {
            if fence.is_none() {
                pending = Some(offset);
            }
        } else if let Some(pos) = pending.take()
            && !content.starts_with("  ")
            && !content.starts_with('\t')
        {
            last = pos;
        }
    }
    pending.unwrap_or(last)
}

/// Whether `line` looks like a GFM table separator row (or partial one still
/// being streamed), e.g. `| --- | :---: |` or `---|---`.
fn looks_like_table_delimiter(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let has_marker = trimmed.contains('-') || trimmed.contains('|');
    has_marker
        && trimmed
            .chars()
            .all(|ch| matches!(ch, '|' | '-' | ':' | ' ' | '\t'))
}

/// Hold back a table that is still open so the reader never sees half a table,
/// while letting normal streaming prose that happens to contain `|` render
/// immediately without getting cut off.
fn held_tail(text: &str) -> &str {
    if text.is_empty() {
        return text;
    }
    let mut fence = None;
    let mut block_start = 0usize;
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        let stripped = strip_quote_markers(content);
        update_fence_state(&mut fence, stripped);
        offset = offset.saturating_add(line.len());
        if fence.is_none() && content.trim().is_empty() {
            block_start = offset;
        }
    }
    if fence.is_some() {
        return text;
    }
    let candidate = &text[block_start..];
    let mut non_empty = candidate
        .lines()
        .map(strip_quote_markers)
        .filter(|line| !line.trim().is_empty());
    let Some(first) = non_empty.next() else {
        return text;
    };
    let looks_like_table = match non_empty.next() {
        None => first.trim_start().starts_with('|'),
        Some(second) => first.contains('|') && looks_like_table_delimiter(second),
    };
    if looks_like_table {
        &text[..block_start]
    } else {
        text
    }
}

fn append_lines(lines: &mut Vec<Line<'static>>, tail: Vec<Line<'static>>) {
    let mut tail = tail;
    if lines.last().is_some_and(blank) {
        while tail.first().is_some_and(blank) {
            tail.remove(0);
        }
    }
    lines.extend(tail);
}

fn trim_trailing_blank(lines: &mut Vec<Line<'static>>) {
    while lines.last().is_some_and(blank) {
        lines.pop();
    }
}
