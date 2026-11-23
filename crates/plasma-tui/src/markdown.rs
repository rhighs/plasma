//! Streaming markdown with a frozen prefix and an open tail.
//!
//! A completed block is parsed once. While a block streams, everything up to
//! the last paragraph break is parsed once and frozen; only the tail after it is
//! parsed again. A table that has not been closed is held back entirely so the
//! reader never sees half a table, and a streaming code fence renders plain
//! until it closes.

use crate::diagram::{self, Diagrams};
use crate::highlight::Highlighter;
use crate::layout::{blank, clip_line, measure, measured, wrap_spans};
use crate::link;
use crate::sanitise::{is_clean, sanitise};
use crate::theme::{TextRole, Theme};
use plasma_tui_core::BlockId;
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::borrow::Cow;
use std::collections::HashMap;
use unicode_width::UnicodeWidthStr;

/// Prose wraps at this column, like an editor ruler; code and tables do not.
const PROSE_WIDTH: u16 = 80;

/// A layout width within a few columns of this keeps prose on one row per paragraph.
pub const UNWRAPPED: u16 = 4_000;

/// The frozen prefix for one streaming block.
#[derive(Debug)]
struct Frozen {
    /// Byte offset in the sanitised source where the frozen prefix ends.
    boundary: usize,
    width: u16,
    theme: Theme,
    lines: Vec<Line<'static>>,
}

impl Frozen {
    fn new(width: u16, theme: Theme) -> Self {
        Self {
            boundary: 0,
            width,
            theme,
            lines: Vec::new(),
        }
    }
}

/// The streaming markdown renderer.
pub struct Markdown {
    highlighter: Highlighter,
    diagrams: Diagrams,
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
            diagrams: Diagrams::default(),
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

    pub fn diagrams_mut(&mut self) -> &mut Diagrams {
        &mut self.diagrams
    }

    /// Record a laid-out diagram. Frozen prefixes drew its fence as code, so
    /// they are parsed again.
    pub fn insert_diagram(
        &mut self,
        source: String,
        width: u16,
        diagram: Option<plasma_protocol::MermaidDiagram>,
    ) {
        self.diagrams.insert(source, width, diagram);
        self.frozen.clear();
    }

    /// Drop the frozen prefix for one block, for example after a revert.
    pub fn forget(&mut self, block: &BlockId) {
        self.frozen.remove(block);
    }

    pub fn clear(&mut self) {
        self.frozen.clear();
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
        let text = if is_clean(text) {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(sanitise(text))
        };
        if closed {
            self.frozen.remove(block);
            return self.parse(block, &text, width, theme, visible, true);
        }
        let boundary = stable_boundary(&text);
        if boundary == 0 {
            let tail = held_tail(&text);
            return self.parse(block, tail, width, theme, visible, false);
        }

        let mut frozen = match self.frozen.remove(block) {
            Some(frozen)
                if frozen.width == width
                    && frozen.theme == theme
                    && frozen.boundary <= text.len()
                    && text.is_char_boundary(frozen.boundary) =>
            {
                frozen
            }
            _ => Frozen::new(width, theme),
        };
        if boundary > frozen.boundary {
            let segment = text[frozen.boundary..boundary].to_string();
            let mut lines = self.parse(block, &segment, width, theme, visible, false);
            trim_trailing_blank(&mut lines);
            if !frozen.lines.is_empty() && !lines.is_empty() {
                frozen.lines.push(Line::default());
            }
            frozen.lines.extend(lines);
            frozen.boundary = boundary;
        }
        let mut lines = frozen.lines.clone();
        let tail = held_tail(&text[frozen.boundary..]);
        let tail_lines = self.parse(block, tail, width, theme, visible, false);
        // The frozen prefix ends at a blank line, but a parse never emits a
        // leading or trailing gap, so the break the source carries between the
        // prefix and the live tail has to be put back here. Without it the tail
        // sits directly under the last frozen line until the block closes and
        // is parsed in one piece.
        if !lines.is_empty() && !tail_lines.is_empty() {
            lines.push(Line::default());
        }
        append_lines(&mut lines, tail_lines);
        self.frozen.insert(block.clone(), frozen);
        trim_trailing_blank(&mut lines);
        lines
    }

    fn parse(
        &mut self,
        block: &BlockId,
        text: &str,
        width: u16,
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
            width,
            block,
            highlighter: &mut self.highlighter,
            diagrams: &mut self.diagrams,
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
            link: None,
            list: Vec::new(),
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
struct ListState {
    ordered: bool,
    next: u64,
}

#[derive(Debug)]
struct TableState {
    alignments: Vec<Alignment>,
    rows: Vec<Vec<String>>,
    header_rows: usize,
    current: Vec<String>,
    cell: String,
}

struct Emitter<'a> {
    theme: Theme,
    width: u16,
    block: &'a BlockId,
    highlighter: &'a mut Highlighter,
    diagrams: &'a mut Diagrams,
    highlight: bool,
    raw: Vec<Raw>,
    inline: Vec<Span<'static>>,
    prefix: Vec<Span<'static>>,
    modifiers: Modifier,
    strong: usize,
    /// The open link's URL and where its text starts in `inline`.
    link: Option<(String, usize)>,
    list: Vec<ListState>,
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
                if let Some(table) = &mut self.table {
                    table.cell.push_str(&text);
                    return;
                }
                self.push_text(&text);
            }
            Event::Code(text) => {
                if let Some(table) = &mut self.table {
                    table.cell.push_str(&text);
                    return;
                }
                let style = self
                    .theme
                    .style(TextRole::InlineCode)
                    .add_modifier(self.inline_modifiers());
                self.inline.push(Span::styled(sanitise(&text), style));
            }
            Event::SoftBreak => {
                if self.table.is_none() {
                    self.inline.push(Span::raw(" ".to_string()));
                }
            }
            Event::HardBreak => {
                if self.table.is_none() {
                    self.flush();
                }
            }
            Event::Rule => {
                self.flush();
                self.raw.push(Raw::Rule);
                self.raw.push(Raw::Blank);
            }
            Event::TaskListMarker(checked) => {
                let indent = "  ".repeat(self.list.len().saturating_sub(1));
                let role = if checked {
                    TextRole::Done
                } else {
                    TextRole::Faint
                };
                let mark = Span::styled(
                    format!("{indent}{} ", self.theme.checkbox(checked)),
                    self.theme.style(role),
                );
                match self.prefix.first_mut() {
                    Some(first) if !self.list.is_empty() => *first = mark,
                    _ => self.prefix = vec![mark],
                }
            }
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                if let Some(table) = &mut self.table {
                    table.cell.push_str(&text);
                    return;
                }
                self.push_text(&text);
            }
            Event::Html(_) | Event::InlineHtml(_) => {}
            Event::FootnoteReference(label) => {
                self.push_text(&format!("[{label}]"));
            }
        }
    }

    fn inline_modifiers(&self) -> Modifier {
        if self.strong > 0 {
            self.modifiers | Modifier::BOLD
        } else {
            self.modifiers
        }
    }

    fn start(&mut self, tag: Tag<'_>, range: &std::ops::Range<usize>) {
        match tag {
            Tag::Paragraph => {
                self.prefix.clear();
                if self.quote > 0 {
                    self.prefix.push(self.bar());
                }
                if let Some(item) = self.list.last() {
                    let marker = if item.ordered {
                        format!("{}{}. ", "  ".repeat(self.list.len() - 1), item.next)
                    } else {
                        format!(
                            "{}{} ",
                            "  ".repeat(self.list.len() - 1),
                            self.theme.bullet()
                        )
                    };
                    self.prefix
                        .insert(0, Span::styled(marker, self.theme.style(TextRole::Faint)));
                }
            }
            Tag::Heading { .. } => {
                self.prefix.clear();
                self.modifiers.insert(Modifier::BOLD);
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
            }
            Tag::CodeBlock(kind) => {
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
                self.list.push(ListState {
                    ordered: start.is_some(),
                    next: start.unwrap_or(1),
                });
            }
            Tag::Item => {
                self.flush();
                self.prefix.clear();
                if self.quote > 0 {
                    self.prefix.push(self.bar());
                }
                if let Some(item) = self.list.last() {
                    let marker = if item.ordered {
                        format!("{}{}. ", "  ".repeat(self.list.len() - 1), item.next)
                    } else {
                        format!(
                            "{}{} ",
                            "  ".repeat(self.list.len() - 1),
                            self.theme.bullet()
                        )
                    };
                    self.prefix
                        .insert(0, Span::styled(marker, self.theme.style(TextRole::Faint)));
                }
            }
            Tag::Table(alignments) => {
                self.flush();
                self.table = Some(TableState {
                    alignments,
                    rows: Vec::new(),
                    header_rows: 0,
                    current: Vec::new(),
                    cell: String::new(),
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
                if let Some(table) = &mut self.table {
                    table.cell.clear();
                }
            }
            Tag::Emphasis => self.modifiers.insert(Modifier::ITALIC),
            Tag::Strong => self.strong += 1,
            Tag::Strikethrough => self.modifiers.insert(Modifier::CROSSED_OUT),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.modifiers.insert(Modifier::UNDERLINED);
                self.link = Some((sanitise(&dest_url), self.inline.len()));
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
                match self.callout {
                    Some(callout) if self.quote > 0 => self.raw.push(Raw::CalloutGap(callout)),
                    _ => self.raw.push(Raw::Blank),
                }
            }
            TagEnd::Heading(level) => {
                if matches!(level, HeadingLevel::H1 | HeadingLevel::H2) {
                    self.raw.push(Raw::Heading {
                        spans: std::mem::take(&mut self.inline),
                        heavy: level == HeadingLevel::H1,
                    });
                } else {
                    self.flush();
                }
                self.modifiers = Modifier::empty();
                self.raw.push(Raw::Blank);
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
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
                self.raw.push(Raw::Blank);
            }
            TagEnd::CodeBlock => {
                if let Some((language, code)) = self.code.take() {
                    let closed = self.code_indented
                        || fence_closed(&self.source[self.code_start..range.end]);
                    let code = code.strip_suffix('\n').unwrap_or(&code).to_string();
                    let source = &self.source[self.code_start..range.end];
                    if language.as_deref() == Some("ui")
                        && (self.final_text
                            || source.ends_with('\n')
                            || self.source[range.end..].starts_with('\n')
                            || self.source[range.end..].starts_with("\r\n"))
                        && ui_fence_closed(source)
                        && let Some(lines) = crate::cards::fence(&code, self.width, self.theme)
                    {
                        self.raw.push(Raw::Fixed(lines));
                        self.raw.push(Raw::Blank);
                        return;
                    }
                    let mermaid = closed
                        && language.as_deref().is_some_and(|language| {
                            language.split_whitespace().next() == Some("mermaid")
                        });
                    if mermaid
                        && let Some(Some(drawn)) =
                            self.diagrams.get(&code, self.width.min(diagram::MAX_WIDTH))
                    {
                        self.raw
                            .push(Raw::Fixed(diagram::lines(drawn, self.width, self.theme)));
                        self.raw.push(Raw::Blank);
                        return;
                    }
                    let lines = self.highlighter.highlight(
                        crate::highlight::Code {
                            block: self.block,
                            fence: self.code_start,
                            language: language.as_deref(),
                            text: &code,
                        },
                        self.width.saturating_sub(2),
                        self.theme,
                        self.highlight && closed,
                    );
                    self.raw.push(Raw::Fixed(panel(
                        lines,
                        language.as_deref(),
                        self.width,
                        self.theme,
                    )));
                    self.raw.push(Raw::Blank);
                }
            }
            TagEnd::List(_) => {
                self.flush();
                self.list.pop();
                if self.list.is_empty() {
                    self.raw.push(Raw::Blank);
                }
            }
            TagEnd::Item => {
                self.flush();
                if let Some(item) = self.list.last_mut()
                    && item.ordered
                {
                    item.next = item.next.saturating_add(1);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.render_table(table);
                    self.raw.push(Raw::Blank);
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
                if let Some(table) = &mut self.table {
                    let cell = sanitise(table.cell.trim());
                    table.current.push(cell);
                    table.cell.clear();
                }
            }
            TagEnd::Emphasis => self.modifiers.remove(Modifier::ITALIC),
            TagEnd::Strong => self.strong = self.strong.saturating_sub(1),
            TagEnd::Strikethrough => self.modifiers.remove(Modifier::CROSSED_OUT),
            TagEnd::Superscript | TagEnd::Subscript => {}
            TagEnd::Link | TagEnd::Image => {
                self.modifiers.remove(Modifier::UNDERLINED);
                if let Some((url, start)) = self.link.take() {
                    self.close_link(&url, start);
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
        let text = sanitise(text);
        if !self.theme.links() || self.link.is_some() {
            self.push_plain(&text);
            return;
        }
        let mut rest = text.as_str();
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
                    .style(TextRole::Primary)
                    .add_modifier(self.modifiers | Modifier::UNDERLINED);
                self.inline.push(Span::styled(link::mark(url, url), style));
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
        let role = if self.strong > 0 {
            TextRole::ProseStrong
        } else {
            TextRole::Primary
        };
        let style = self.theme.style(role).add_modifier(self.inline_modifiers());
        let floor = self.link.as_ref().map_or(0, |(_, start)| *start);
        if self.inline.len() > floor
            && let Some(last) = self.inline.last_mut()
            && last.style == style
            && !link::marked(&last.content)
        {
            last.content.to_mut().push_str(text);
            return;
        }
        self.inline.push(Span::styled(text.to_string(), style));
    }

    /// Make a link's text clickable where the terminal allows it, and show
    /// where it goes: the host beside clickable text, the full URL otherwise.
    fn close_link(&mut self, url: &str, start: usize) {
        if url.is_empty() || url == "#" {
            return;
        }
        if let Some(table) = &mut self.table {
            table.cell.push_str(&format!(" ({url})"));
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

    /// The quote bar, in the callout's colour inside a callout.
    fn bar(&self) -> Span<'static> {
        let role = self.callout.map_or(TextRole::Faint, |callout| callout.role);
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
        for span in &mut self.prefix {
            if span.content == bar {
                span.style = self.theme.style(callout.role);
            }
        }
    }

    fn flush(&mut self) {
        if self.quote_fresh && self.quote > 0 && !self.inline.is_empty() {
            self.open_named_callout();
        }
        if self.inline.is_empty() && self.prefix.is_empty() {
            return;
        }
        let lead = std::mem::take(&mut self.prefix);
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
        let gap = 2usize;
        let available = usize::from(self.width.max(1));
        let mut widths: Vec<usize> = (0..columns)
            .map(|column| {
                table
                    .rows
                    .iter()
                    .map(|row| {
                        row.get(column)
                            .map_or(0, |cell| UnicodeWidthStr::width(cell.as_str()))
                    })
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let total =
            |widths: &[usize]| widths.iter().sum::<usize>() + gap * columns.saturating_sub(1);
        while total(&widths) > available && widths.iter().any(|width| *width > 3) {
            if let Some(widest) = widths
                .iter()
                .enumerate()
                .max_by_key(|(_, width)| **width)
                .map(|(index, _)| index)
            {
                widths[widest] = widths[widest].saturating_sub(1);
            }
        }
        let mut lines: Vec<Line<'static>> = Vec::new();
        for (index, row) in table.rows.iter().enumerate() {
            let header = index < table.header_rows;
            let cells: Vec<Vec<Line<'static>>> = (0..columns)
                .map(|column| {
                    let text = row.get(column).map_or("", String::as_str);
                    let style = if header {
                        self.theme
                            .style(TextRole::Primary)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        self.theme.style(TextRole::Primary)
                    };
                    wrap_cell(text, widths[column], style, self.width, self.theme)
                })
                .collect();
            let height = cells.iter().map(Vec::len).max().unwrap_or(1);
            for line_index in 0..height {
                let mut spans = Vec::new();
                for (column, cell) in cells.iter().enumerate() {
                    if column > 0 {
                        spans.push(Span::raw(" ".repeat(gap)));
                    }
                    let line = cell.get(line_index);
                    let used = line.map_or(0, measured);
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
                }
                lines.push(Line::from(spans));
            }
            if header && index + 1 == table.header_rows {
                let rule = widths
                    .iter()
                    .map(|width| self.theme.rule(u16::try_from(*width).unwrap_or(u16::MAX)))
                    .collect::<Vec<_>>()
                    .join(&" ".repeat(gap));
                lines.push(Line::from(Span::styled(
                    rule,
                    self.theme.style(TextRole::Faint),
                )));
            }
        }
        self.raw.push(Raw::Fixed(lines));
    }

    fn finish(self) -> Vec<Line<'static>> {
        let prose = if self.width >= UNWRAPPED - 8 {
            self.width
        } else {
            self.width.min(PROSE_WIDTH)
        };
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
        return lines
            .into_iter()
            .map(|line| {
                let mut spans = vec![bar.clone()];
                spans.extend(line.spans);
                Line::from(spans)
            })
            .collect();
    };
    let total = usize::from(width);
    let longest = lines.iter().map(measured).max().unwrap_or(0);
    let inner = longest
        .max(usize::from(width.min(PROSE_WIDTH)).saturating_sub(2))
        .min(total.saturating_sub(2));
    let row = |spans: Vec<Span<'static>>| {
        let used: usize = spans
            .iter()
            .map(|span| measure(span.content.as_ref()))
            .sum();
        let mut out = vec![Span::styled(" ", Style::default().bg(color))];
        out.extend(
            spans
                .into_iter()
                .map(|span| Span::styled(span.content, span.style.bg(color))),
        );
        out.push(Span::styled(
            " ".repeat(inner.saturating_sub(used) + 1),
            Style::default().bg(color),
        ));
        Line::from(out)
    };
    let label = language
        .map(|language| sanitise(language.split_whitespace().next().unwrap_or_default()))
        .filter(|language| !language.is_empty());
    let top = match label {
        Some(label) => row(vec![
            Span::raw(" ".repeat(inner.saturating_sub(measure(&label)))),
            Span::styled(label, theme.style(TextRole::Faint)),
        ]),
        None => row(Vec::new()),
    };
    let mut out = vec![top];
    out.extend(lines.into_iter().map(|line| row(line.spans)));
    out.push(row(Vec::new()));
    out
}

fn callout_top(callout: Callout, width: u16, theme: Theme) -> Line<'static> {
    let [corner, _, _, _] = theme.corners();
    let style = theme.style(callout.role);
    let used = measure(corner) + 2 + measure(callout.label) + 1;
    let rest = u16::try_from(usize::from(width).saturating_sub(used)).unwrap_or(0);
    Line::from(vec![
        Span::styled(format!("{corner}{} ", theme.rule(1)), style),
        Span::styled(callout.label, style.add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {}", theme.rule(rest)), style),
    ])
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

/// A top-level heading, centred between rules that span the prose column.
/// A title too long for one line is wrapped, centred, and underlined by a rule.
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
    if title + 8 <= total {
        let side = total - title - 2;
        let mut line = vec![rule(side / 2), Span::raw(" ")];
        line.extend(spans);
        line.push(Span::raw(" "));
        line.push(rule(side - side / 2));
        return vec![Line::from(line)];
    }
    let mut lines: Vec<Line<'static>> = wrap_spans(&spans, width)
        .into_iter()
        .map(|line| {
            let mut centred = vec![Span::raw(
                " ".repeat(total.saturating_sub(measured(&line)) / 2),
            )];
            centred.extend(line.spans);
            Line::from(centred)
        })
        .collect();
    lines.push(Line::from(rule(total)));
    lines
}

fn wrap_cell(
    text: &str,
    width: usize,
    style: Style,
    total: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let width = u16::try_from(width.max(1)).unwrap_or(total.max(1));
    let mut lines = wrap_spans(&[Span::styled(text.to_string(), style)], width);
    for line in &mut lines {
        *line = clip_line(std::mem::take(line), width, theme);
    }
    lines
}

/// Whether a code block's source range ended with its closing fence.
fn fence_closed(source: &str) -> bool {
    source
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| {
            let line = line.trim_start();
            line.starts_with("```") || line.starts_with("~~~")
        })
}

fn ui_fence_closed(source: &str) -> bool {
    let mut lines = source.lines();
    let Some(open) = lines.next().map(str::trim_start) else {
        return false;
    };
    let count = open.bytes().take_while(|byte| *byte == b'`').count();
    count >= 3
        && lines.next_back().is_some_and(|line| {
            let line = line.trim();
            line.len() >= count && line.bytes().all(|byte| byte == b'`')
        })
}

/// The last paragraph break that is outside a code fence.
fn stable_boundary(text: &str) -> usize {
    let mut in_fence = false;
    let mut last = 0usize;
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let trimmed = trimmed.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }
        offset = offset.saturating_add(line.len());
        if !in_fence && trimmed.trim().is_empty() {
            last = offset;
        }
    }
    last
}

/// Hold back a table that is still open. The tail is at most one markdown block,
/// so a table-looking paragraph at its end is the only construct that can be
/// half-written; prose containing pipes is held too, which is conservative.
fn held_tail(text: &str) -> &str {
    if text.is_empty() {
        return text;
    }
    let mut in_fence = false;
    let mut block_start = 0usize;
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let trimmed = trimmed.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }
        offset = offset.saturating_add(line.len());
        if !in_fence && trimmed.trim().is_empty() {
            block_start = offset;
        }
    }
    let candidate = &text[block_start..];
    let looks_like_table = candidate
        .lines()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| {
            let line = line.trim_start();
            line.starts_with('|') || line.matches('|').count() >= 2
        });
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
