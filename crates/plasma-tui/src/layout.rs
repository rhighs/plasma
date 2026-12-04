use crate::sanitise::{is_clean, one_line, sanitise};
use crate::theme::{TextRole, Theme};
use plasma_tui_core::goal::{GoalFooter, GoalState};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub const MIN_VIEWPORT: u16 = 6;
pub const MAX_VIEWPORT: u16 = 22;
pub const NARROW_WIDTH: u16 = 60;
pub const REQUEST_ROWS: u16 = 10;
pub const COMPOSER_INSET: u16 = 4;
pub const TAIL_GAP: u16 = 1;

pub fn inline_height(total: u16) -> u16 {
    let preferred = (total / 3).clamp(MIN_VIEWPORT, MAX_VIEWPORT);
    preferred.min(total.saturating_sub(1).max(2)).min(total)
}

pub fn inline_panel_height(total: u16, prompt: u16, live: bool, agents: u16, pending: u16) -> u16 {
    let base = inline_height(total);
    if agents == 0 {
        return base;
    }
    let capacity = |height| {
        viewport_with_pending(
            Rect::new(0, 0, 1, height),
            prompt,
            0,
            live,
            u16::MAX,
            pending,
        )
        .agents
        .height
    };
    if capacity(base) >= agents {
        return base;
    }
    total
        .saturating_sub(capacity(total).saturating_sub(agents))
        .max(base)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    pub tail: Rect,
    pub request: Rect,
    pub live: Rect,
    pub pending: Rect,
    pub agents: Rect,
    pub rule: Rect,
    pub prompt: Rect,
    pub bottom: Rect,
    pub status: Rect,
}

pub fn viewport_layout(
    area: Rect,
    prompt_lines: u16,
    request_rows: u16,
    live: bool,
    agent_rows: u16,
) -> Viewport {
    viewport_with_pending(area, prompt_lines, request_rows, live, agent_rows, 0)
}

pub fn viewport_with_pending(
    area: Rect,
    prompt_lines: u16,
    request_rows: u16,
    live: bool,
    agent_rows: u16,
    pending_rows: u16,
) -> Viewport {
    let status_height = area.height.min(1);
    let bottom_height = u16::from(area.height >= 3 && (pending_rows == 0 || area.height >= 7));
    let rule_height = area.height.saturating_sub(3).min(1);
    let live_height = u16::from(live && area.height >= MIN_VIEWPORT);
    let tail_min = u16::from(area.height >= 5);
    let live_gap = u16::from(live && area.height >= 7 && pending_rows == 0);
    let chrome = status_height + bottom_height + rule_height + live_height + tail_min + live_gap;
    let prompt_min = u16::from(area.height >= 2);
    let pending_height = pending_rows
        .min(3)
        .min(area.height.saturating_sub(chrome + prompt_min));
    let prompt_height = prompt_lines
        .max(prompt_min)
        .min(area.height.saturating_sub(chrome + pending_height));
    let remaining = area
        .height
        .saturating_sub(chrome + pending_height + prompt_height);
    let agents_height = agent_rows.min(remaining);
    let request_height = request_rows
        .min(REQUEST_ROWS)
        .min(remaining - agents_height);
    let live_gap = live_gap.max(live_height.min(remaining - agents_height - request_height));
    let status_y = area.bottom() - status_height;
    let agents_y = status_y - agents_height;
    let bottom_y = agents_y - bottom_height;
    let prompt_y = bottom_y - prompt_height;
    let rule_y = prompt_y - rule_height;
    let pending_y = rule_y - pending_height;
    let live_y = pending_y - live_height;
    let request_y = live_y - live_gap - request_height;
    let tail_height = request_y - area.y;
    let gap = TAIL_GAP
        .saturating_sub(if request_height == 0 { live_gap } else { 0 })
        .min(tail_height.saturating_sub(1));
    Viewport {
        tail: Rect::new(area.x, area.y, area.width, tail_height - gap),
        request: Rect::new(area.x, request_y, area.width, request_height),
        live: Rect::new(area.x, live_y, area.width, live_height),
        pending: Rect::new(area.x, pending_y, area.width, pending_height),
        rule: Rect::new(area.x, rule_y, area.width, rule_height),
        prompt: Rect::new(area.x, prompt_y, area.width, prompt_height),
        bottom: Rect::new(area.x, bottom_y, area.width, bottom_height),
        agents: Rect::new(area.x, agents_y, area.width, agents_height),
        status: Rect::new(area.x, status_y, area.width, status_height),
    }
}

pub fn expand_tabs(input: &str) -> String {
    if !input.contains('\t') {
        return input.to_owned();
    }
    expand_tabs_from(input, &mut 0)
}

pub fn expand_tabs_from(input: &str, column: &mut usize) -> String {
    let mut out = String::with_capacity(input.len());
    for grapheme in input.graphemes(true) {
        if grapheme == "\t" {
            let stop = 4 - *column % 4;
            out.extend(std::iter::repeat_n(' ', stop));
            *column += stop;
            continue;
        }
        if grapheme == "\n" {
            out.push('\n');
            *column = 0;
            continue;
        }
        out.push_str(grapheme);
        *column += grapheme_width(grapheme);
    }
    out
}

pub fn grapheme_width(grapheme: &str) -> usize {
    if grapheme.len() == 1 {
        let b = grapheme.as_bytes()[0];
        return usize::from((0x20..0x7f).contains(&b));
    }
    if grapheme.chars().all(char::is_control) {
        return 0;
    }
    UnicodeWidthStr::width(grapheme)
}

pub fn measure(input: &str) -> usize {
    if input.is_ascii() && !input.contains('\u{1b}') {
        return input
            .bytes()
            .filter(|byte| (0x20..0x7f).contains(byte))
            .count();
    }
    if is_clean(input) {
        return input.graphemes(true).map(grapheme_width).sum();
    }
    sanitise(input).graphemes(true).map(grapheme_width).sum()
}

pub fn wrap_spans(spans: &[Span<'static>], width: u16) -> Vec<Line<'static>> {
    wrap_spans_cursor(spans, width, None).0
}

pub(crate) fn wrap_spans_cursor(
    spans: &[Span<'static>],
    width: u16,
    cursor_span: Option<usize>,
) -> (Vec<Line<'static>>, Option<usize>) {
    let limit = usize::from(width.max(1));
    let total_bytes: usize = spans.iter().map(|span| span.content.len()).sum();
    if total_bytes <= limit
        && spans
            .iter()
            .all(|span| span.content.bytes().all(|b| (0x20..0x7f).contains(&b)))
    {
        let mut merged: Vec<Span<'static>> = Vec::with_capacity(spans.len());
        let mut has_cursor = false;
        for (idx, span) in spans.iter().enumerate() {
            if span.content.is_empty() {
                continue;
            }
            if cursor_span == Some(idx) {
                has_cursor = true;
            }
            if let Some(last) = merged.last_mut()
                && last.style == span.style
            {
                last.content.to_mut().push_str(&span.content);
                continue;
            }
            merged.push(span.clone());
        }
        if let Some(last) = merged.last_mut()
            && !last.style.add_modifier.contains(Modifier::REVERSED)
        {
            let trimmed = last.content.trim_end_matches(' ').len();
            if trimmed != last.content.len() {
                last.content.to_mut().truncate(trimmed);
            }
            if last.content.is_empty() {
                merged.pop();
            }
        }
        return (vec![Line::from(merged)], has_cursor.then_some(0));
    }
    let mut clusters: Vec<Cluster<'_>> = Vec::with_capacity(total_bytes);
    for (idx, span) in spans.iter().enumerate() {
        let is_cursor = cursor_span == Some(idx);
        for grapheme in span.content.graphemes(true) {
            clusters.push(Cluster {
                text: grapheme,
                style: span.style,
                width: grapheme_width(grapheme),
                whitespace: grapheme.chars().all(char::is_whitespace),
                cursor: is_cursor,
            });
        }
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut current: Vec<Cluster<'_>> = Vec::new();
    let mut current_width = 0usize;
    let mut cursor_row: Option<usize> = None;

    for cluster in clusters {
        if cluster.text == "\n" {
            push_line(&mut lines, std::mem::take(&mut current), &mut cursor_row);
            current_width = 0;
            continue;
        }
        if cluster.text == "\r" {
            continue;
        }
        loop {
            if current.is_empty() {
                current_width = cluster.width;
                current.push(cluster);
                break;
            }
            if current_width.saturating_add(cluster.width) <= limit {
                current_width = current_width.saturating_add(cluster.width);
                current.push(cluster);
                break;
            }
            let Some(index) = current.iter().rposition(|item| item.whitespace) else {
                push_line(&mut lines, std::mem::take(&mut current), &mut cursor_row);
                current_width = 0;
                continue;
            };
            let mut remainder = current.split_off(index.saturating_add(1));
            trim_trailing(&mut current);
            if current.is_empty() {
                current.clear();
            } else {
                push_line(&mut lines, std::mem::take(&mut current), &mut cursor_row);
            }
            trim_leading(&mut remainder);
            current = remainder;
            current_width = current.iter().map(|item| item.width).sum();
        }
    }
    if !current.is_empty() || lines.is_empty() {
        push_line(&mut lines, current, &mut cursor_row);
    }
    (lines, cursor_row)
}

pub fn wrap_text(input: &str, width: u16, style: Style) -> Vec<Line<'static>> {
    let text = expand_tabs(&sanitise(input));
    let mut lines = Vec::new();
    for logical in text.split('\n') {
        if logical.is_empty() {
            lines.push(Line::default());
            continue;
        }
        lines.extend(wrap_spans(
            &[Span::styled(logical.to_string(), style)],
            width,
        ));
    }
    if lines.is_empty() {
        lines.push(Line::default());
    }
    lines
}

pub fn clip_line(line: Line<'static>, width: u16, theme: Theme) -> Line<'static> {
    let limit = usize::from(width.max(1));
    if measured(&line) <= limit {
        return line;
    }
    let marker = theme.overflow();
    let keep = limit.saturating_sub(grapheme_width(marker));
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    for span in line.spans {
        let mut text = String::new();
        for grapheme in span.content.graphemes(true) {
            let width = grapheme_width(grapheme);
            if used.saturating_add(width) > keep {
                if !text.is_empty() {
                    spans.push(Span::styled(text, span.style));
                }
                spans.push(Span::styled(
                    marker.to_string(),
                    theme.style(TextRole::Faint),
                ));
                return Line::from(spans);
            }
            text.push_str(grapheme);
            used = used.saturating_add(width);
        }
        if !text.is_empty() {
            spans.push(Span::styled(text, span.style));
        }
    }
    spans.push(Span::styled(
        marker.to_string(),
        theme.style(TextRole::Faint),
    ));
    Line::from(spans)
}

pub fn measured(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .map(|span| measure(span.content.as_ref()))
        .sum()
}

pub fn blank(line: &Line<'_>) -> bool {
    line.spans.iter().all(|span| {
        let text = span.content.as_ref();
        if text.is_ascii() && !text.contains('\u{1b}') {
            return !text.bytes().any(|b| (0x20..0x7f).contains(&b));
        }
        if !is_clean(text) {
            return measure(text) == 0;
        }
        text.graphemes(true)
            .all(|grapheme| grapheme_width(grapheme) == 0)
    })
}

#[derive(Debug, Clone, Copy)]
struct Cluster<'a> {
    text: &'a str,
    style: Style,
    width: usize,
    whitespace: bool,
    cursor: bool,
}

fn trim_leading(clusters: &mut Vec<Cluster<'_>>) {
    let leading = clusters
        .iter()
        .take_while(|cluster| {
            cluster.whitespace
                && !cluster.cursor
                && !cluster.style.add_modifier.contains(Modifier::REVERSED)
        })
        .count();
    clusters.drain(..leading);
}

fn trim_trailing(clusters: &mut Vec<Cluster<'_>>) {
    while clusters.last().is_some_and(|cluster| {
        cluster.whitespace
            && !cluster.cursor
            && !cluster.style.add_modifier.contains(Modifier::REVERSED)
    }) {
        clusters.pop();
    }
}

fn push_line(
    lines: &mut Vec<Line<'static>>,
    clusters: Vec<Cluster<'_>>,
    cursor_row: &mut Option<usize>,
) {
    if clusters.iter().any(|cluster| cluster.cursor) {
        *cursor_row = Some(lines.len());
    }
    let mut spans: Vec<Span<'static>> = Vec::new();
    for cluster in clusters {
        if let Some(last) = spans.last_mut()
            && last.style == cluster.style
        {
            last.content.to_mut().push_str(cluster.text);
            continue;
        }
        spans.push(Span::styled(cluster.text.to_string(), cluster.style));
    }
    if let Some(last) = spans.last_mut()
        && !last.style.add_modifier.contains(Modifier::REVERSED)
    {
        let trimmed = last.content.trim_end_matches(' ').len();
        if trimmed != last.content.len() {
            last.content.to_mut().truncate(trimmed);
        }
        if last.content.is_empty() {
            spans.pop();
        }
    }
    lines.push(Line::from(spans));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentKind {
    Model,
    Reasoning,
    Context,
    Cost,
    Goal,
    Place,
    Waiting,
    Questions,
    Subagents,
    BgShells,
    Keyword,
    Connection,
    SystemCpu,
    SystemRam,
    SystemDisk,
    GovernorIdle,
    GovernorActive,
    GovernorQueued,
}

impl SegmentKind {
    pub fn is_primary(self) -> bool {
        matches!(
            self,
            Self::Model
                | Self::Goal
                | Self::Waiting
                | Self::Questions
                | Self::Subagents
                | Self::BgShells
                | Self::Connection
                | Self::GovernorQueued
        )
    }

    fn drop_rank(self) -> u8 {
        match self {
            Self::SystemDisk => 0,
            Self::SystemRam => 1,
            Self::SystemCpu => 2,
            Self::GovernorIdle => 3,
            Self::Place => 4,
            Self::GovernorActive => 5,
            Self::Context => 6,
            Self::Cost => 7,
            Self::Reasoning => 8,
            Self::Keyword => 9,
            Self::Model
            | Self::Goal
            | Self::Waiting
            | Self::Questions
            | Self::Subagents
            | Self::BgShells
            | Self::Connection
            | Self::GovernorQueued => 10,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StatusInput<'a> {
    pub model: Option<&'a str>,
    pub no_model: bool,
    pub context: Option<plasma_tui_core::ContextUsage>,
    pub cost: Option<f64>,
    pub directory: Option<&'a str>,
    pub branch: Option<&'a str>,
    pub goal: Option<&'a GoalFooter>,
    pub waiting: u32,
    pub questions: u32,
    pub subagents: usize,
    pub bg_shells: usize,
    pub connection: Option<plasma_tui_core::ConnectionStatus>,
    pub attention: bool,
    pub focused: bool,
    pub expanded: bool,
    pub system_stats: Option<plasma_tui_core::SystemStats>,
    pub resources: Option<&'a plasma_protocol::ResourceStatus>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SegmentPart {
    pub text: String,
    pub role: TextRole,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub kind: SegmentKind,
    pub parts: Vec<SegmentPart>,
}

impl Segment {
    fn plain(kind: SegmentKind, text: impl Into<String>, role: TextRole) -> Self {
        Self {
            kind,
            parts: vec![SegmentPart {
                text: text.into(),
                role,
            }],
        }
    }

    pub fn text(&self) -> String {
        self.parts.iter().map(|part| part.text.as_str()).collect()
    }
}

pub fn status_segments(input: &StatusInput<'_>) -> Vec<Segment> {
    status_segments_for_width(input, false, Theme::default())
}

fn status_segments_for_width(input: &StatusInput<'_>, narrow: bool, theme: Theme) -> Vec<Segment> {
    let overflow = theme.overflow();
    let mut segments = Vec::new();
    if let Some(model) = input.model {
        let (name, effort) = model
            .split_once('#')
            .map_or((model, None), |(name, effort)| (name, Some(effort)));
        let name = if narrow && !name.contains(' ') {
            name.rsplit('/').next().unwrap_or(name)
        } else {
            name
        };
        segments.push(Segment::plain(
            SegmentKind::Model,
            one_line(name).replace('\t', " "),
            TextRole::Primary,
        ));
        if let Some(effort) = effort.filter(|effort| !effort.is_empty()) {
            let role = match effort.to_ascii_lowercase().as_str() {
                "none" | "off" => TextRole::Effort(0),
                "minimal" => TextRole::Effort(1),
                "low" => TextRole::Effort(2),
                "medium" => TextRole::Effort(3),
                "high" => TextRole::Effort(4),
                "xhigh" | "max" => TextRole::Effort(5),
                _ => TextRole::Dim,
            };
            segments.push(Segment::plain(
                SegmentKind::Reasoning,
                one_line(effort).replace('\t', " "),
                role,
            ));
        }
    }
    if input.model.is_none() && input.no_model {
        segments.push(Segment::plain(
            SegmentKind::Model,
            "no model",
            TextRole::Warning,
        ));
    }
    if let Some(context) = input.context
        && let (Some(window), Some(percent)) = (context.window, context.percent())
    {
        let role = match context.level() {
            plasma_tui_core::UsageLevel::Normal => TextRole::Dim,
            plasma_tui_core::UsageLevel::Warning => TextRole::Warning,
            plasma_tui_core::UsageLevel::Critical => TextRole::Error,
        };
        segments.push(Segment::plain(
            SegmentKind::Context,
            if narrow {
                format!("ctx {percent:.0}%")
            } else {
                format!(
                    "{percent:.0}% {}/{}",
                    plasma_tui_core::token_count(context.used),
                    plasma_tui_core::token_count(window)
                )
            },
            role,
        ));
    }
    if let Some(cost) = input.cost
        && cost > 0.0
    {
        segments.push(Segment::plain(
            SegmentKind::Cost,
            format!("${cost:.2}"),
            TextRole::Dim,
        ));
    }
    if let Some(directory) = input.directory {
        let place = match input.branch {
            Some(branch) => format!("{} {branch}", shorten_with(directory, 32, overflow)),
            None => shorten_with(directory, 40, overflow),
        };
        segments.push(Segment::plain(
            SegmentKind::Place,
            one_line(&place).replace('\t', " "),
            TextRole::Faint,
        ));
    }
    if input.subagents > 0 {
        segments.push(Segment::plain(
            SegmentKind::Subagents,
            format!(
                "{} {}",
                input.subagents,
                if input.subagents == 1 {
                    "subagent"
                } else {
                    "subagents"
                }
            ),
            TextRole::Running,
        ));
    }
    if input.bg_shells > 0 {
        segments.push(Segment::plain(
            SegmentKind::BgShells,
            format!("{} bg", input.bg_shells),
            TextRole::CommandPrompt,
        ));
    }
    if input.waiting > 0 {
        segments.push(Segment::plain(
            SegmentKind::Waiting,
            format!("{} waiting", input.waiting),
            TextRole::Waiting,
        ));
    }
    if input.questions > 0 {
        segments.push(Segment::plain(
            SegmentKind::Questions,
            format!(
                "{} {}",
                input.questions,
                if input.questions == 1 {
                    "question"
                } else {
                    "questions"
                }
            ),
            TextRole::Info,
        ));
    }
    let connection = input.connection.and_then(|status| match status {
        plasma_tui_core::ConnectionStatus::Connected => None,
        plasma_tui_core::ConnectionStatus::Connecting => Some(("connecting", TextRole::Waiting)),
        plasma_tui_core::ConnectionStatus::Disconnected => {
            Some(("offline", TextRole::FeedbackError))
        }
    });
    if let Some((label, role)) = connection {
        segments.push(Segment::plain(SegmentKind::Connection, label, role));
    } else if input.attention {
        segments.push(Segment::plain(
            SegmentKind::Connection,
            "new output",
            TextRole::Attention,
        ));
    }
    if input.expanded {
        segments.push(Segment::plain(
            SegmentKind::Keyword,
            "calls expanded",
            TextRole::Dim,
        ));
    }
    if let Some(stats) = input.system_stats {
        append_system_stats(&mut segments, stats, narrow);
    }
    if let Some(resources) = input.resources {
        append_governor_stats(&mut segments, resources, narrow);
    }
    if let Some(goal) = input.goal {
        segments.push(goal_segment(goal));
    }
    segments
}

const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;

fn metric_role(percent: u8, warning: u8, critical: u8) -> TextRole {
    if percent >= critical {
        TextRole::FeedbackError
    } else if percent >= warning {
        TextRole::FeedbackWarning
    } else {
        TextRole::SystemStats
    }
}

fn disk_role(available: u64, total: Option<u64>) -> TextRole {
    let total = total.filter(|t| *t > 0);
    let critical = total.map_or(5 * GIB, |t| (5 * GIB).min(t / 20));
    let warning = total.map_or(15 * GIB, |t| (15 * GIB).min(t / 10));
    if available < critical {
        TextRole::FeedbackError
    } else if available < warning {
        TextRole::FeedbackWarning
    } else {
        TextRole::SystemStats
    }
}

fn append_system_stats(
    segments: &mut Vec<Segment>,
    stats: plasma_tui_core::SystemStats,
    narrow: bool,
) {
    for (kind, label, value, warn_at) in [
        (SegmentKind::SystemCpu, "cpu", stats.cpu_percent, 70_u8),
        (SegmentKind::SystemRam, "ram", stats.memory_percent, 75_u8),
    ] {
        let Some(pct) = value.filter(|v| *v <= 100) else {
            continue;
        };
        let role = metric_role(pct, warn_at, 90);
        let parts = vec![
            SegmentPart {
                text: format!("{label} "),
                role: TextRole::SystemStats,
            },
            SegmentPart {
                text: format!("{pct}%"),
                role,
            },
        ];
        segments.push(Segment { kind, parts });
    }
    if let Some(avail) = stats.disk_available {
        let role = disk_role(avail, stats.disk_total);
        let free = free_text(avail);
        let parts = if narrow {
            vec![SegmentPart { text: free, role }]
        } else {
            vec![
                SegmentPart {
                    text: "disk ".to_string(),
                    role: TextRole::SystemStats,
                },
                SegmentPart { text: free, role },
            ]
        };
        segments.push(Segment {
            kind: SegmentKind::SystemDisk,
            parts,
        });
    }
}

pub fn compact_bytes(bytes: u64) -> String {
    if bytes >= TIB {
        let tb = bytes as f64 / TIB as f64;
        format!("{tb:.1}T").replace(".0T", "T")
    } else if bytes >= GIB {
        let gb = bytes as f64 / GIB as f64;
        if (gb * 10.0).round() >= 10_240.0 {
            "1T".to_owned()
        } else {
            format!("{gb:.1}G").replace(".0G", "G")
        }
    } else {
        let mib = bytes.div_ceil(1 << 20);
        if mib >= 1024 {
            "1G".to_owned()
        } else {
            format!("{mib}M")
        }
    }
}

fn append_governor_stats(
    segments: &mut Vec<Segment>,
    status: &plasma_protocol::ResourceStatus,
    narrow: bool,
) {
    if !status.enabled {
        return;
    }
    let mem_role = if status.mem_limit_bytes > 0 {
        let pct = ((u128::from(status.mem_used_bytes) * 100) / u128::from(status.mem_limit_bytes))
            .min(100) as u8;
        metric_role(pct, 80, 95)
    } else {
        TextRole::SystemStats
    };
    if status.queued > 0 {
        if narrow {
            segments.push(Segment::plain(
                SegmentKind::GovernorQueued,
                format!("{} queued", status.queued),
                TextRole::Waiting,
            ));
            return;
        }
        let mut parts = vec![SegmentPart {
            text: "gov ".to_owned(),
            role: TextRole::SystemStats,
        }];
        if status.active > 0 {
            parts.push(SegmentPart {
                text: format!("{} run ", status.active),
                role: TextRole::Running,
            });
        }
        parts.push(SegmentPart {
            text: format!("{} queued", status.queued),
            role: TextRole::Waiting,
        });
        if status.mem_limit_bytes > 0 {
            parts.push(SegmentPart {
                text: format!(
                    " {}/{}",
                    compact_bytes(status.mem_used_bytes),
                    compact_bytes(status.mem_limit_bytes)
                ),
                role: mem_role,
            });
        }
        segments.push(Segment {
            kind: SegmentKind::GovernorQueued,
            parts,
        });
        return;
    }
    if status.active > 0 {
        let mut parts = vec![
            SegmentPart {
                text: "gov ".to_owned(),
                role: TextRole::SystemStats,
            },
            SegmentPart {
                text: format!("{} run", status.active),
                role: TextRole::Running,
            },
        ];
        if !narrow && status.mem_limit_bytes > 0 {
            parts.push(SegmentPart {
                text: format!(
                    " {}/{}",
                    compact_bytes(status.mem_used_bytes),
                    compact_bytes(status.mem_limit_bytes)
                ),
                role: mem_role,
            });
        }
        segments.push(Segment {
            kind: SegmentKind::GovernorActive,
            parts,
        });
        return;
    }
    segments.push(Segment {
        kind: SegmentKind::GovernorIdle,
        parts: vec![
            SegmentPart {
                text: "gov ".to_owned(),
                role: TextRole::SystemStats,
            },
            SegmentPart {
                text: "on".to_owned(),
                role: TextRole::Dim,
            },
        ],
    });
}

pub fn free_text(bytes: u64) -> String {
    if bytes >= 10 * TIB {
        format!("{}T free", bytes >> 40)
    } else if bytes >= TIB {
        let tb = bytes as f64 / TIB as f64;
        format!("{tb:.1}T free").replace(".0T", "T")
    } else if bytes >= 10 * GIB {
        format!("{}G free", bytes >> 30)
    } else if bytes >= GIB {
        let gb = bytes as f64 / GIB as f64;
        format!("{gb:.1}G free").replace(".0G", "G")
    } else if bytes >= 1 << 20 {
        format!("{}M free", bytes >> 20)
    } else {
        format!("{bytes}B free")
    }
}

pub fn fitted_segments(input: &StatusInput<'_>, width: u16, theme: Theme) -> Vec<Segment> {
    let narrow = width < NARROW_WIDTH;
    let mut segments = status_segments_for_width(input, narrow, theme);
    if narrow {
        segments.retain(|segment| {
            segment.kind.is_primary()
                || matches!(
                    segment.kind,
                    SegmentKind::Context
                        | SegmentKind::SystemCpu
                        | SegmentKind::SystemRam
                        | SegmentKind::SystemDisk
                        | SegmentKind::GovernorIdle
                        | SegmentKind::GovernorActive
                        | SegmentKind::GovernorQueued
                )
        });
    }
    loop {
        let rendered = render_segments(&segments, theme);
        if measured(&rendered) <= usize::from(width) {
            return segments;
        }
        let Some(next) = segments
            .iter()
            .filter(|segment| !segment.kind.is_primary())
            .min_by_key(|segment| segment.kind.drop_rank())
            .map(|segment| segment.kind)
        else {
            let at = segments
                .iter()
                .position(|segment| segment.kind == SegmentKind::Model)
                .or_else(|| {
                    segments.iter().position(|segment| {
                        !matches!(
                            segment.kind,
                            SegmentKind::Goal
                                | SegmentKind::Subagents
                                | SegmentKind::GovernorQueued
                        )
                    })
                })
                .or_else(|| {
                    segments
                        .iter()
                        .position(|segment| segment.kind == SegmentKind::GovernorQueued)
                });
            let Some(at) = at else {
                return segments;
            };
            let excess = measured(&rendered) - usize::from(width);
            let prev_width = measure(&segments[at].text());
            let room = prev_width.saturating_sub(excess);
            if room == 0 {
                segments.remove(at);
            } else {
                let fitted = fit_segment_parts(&segments[at].parts, room, theme.overflow());
                let next_width: usize = fitted.iter().map(|part| measure(&part.text)).sum();
                if fitted.is_empty() || next_width >= prev_width {
                    segments.remove(at);
                } else {
                    segments[at].parts = fitted;
                }
            }
            continue;
        };
        segments.retain(|segment| segment.kind != next);
    }
}

fn fit_segment_parts(parts: &[SegmentPart], room: usize, overflow: &str) -> Vec<SegmentPart> {
    let total: usize = parts.iter().map(|part| measure(&part.text)).sum();
    if total <= room {
        return parts.to_vec();
    }
    let mark_w = grapheme_width(overflow);
    let (keep, append_mark) = if room < mark_w {
        (room, false)
    } else {
        (room - mark_w, true)
    };
    let mut out = Vec::new();
    let mut used = 0usize;
    for part in parts {
        let mut text = String::new();
        let mut clipped = false;
        for grapheme in part.text.graphemes(true) {
            let w = grapheme_width(grapheme);
            if used.saturating_add(w) > keep {
                clipped = true;
                break;
            }
            text.push_str(grapheme);
            used = used.saturating_add(w);
        }
        if !text.is_empty() {
            out.push(SegmentPart {
                text,
                role: part.role,
            });
        }
        if clipped {
            break;
        }
    }
    if append_mark {
        out.push(SegmentPart {
            text: overflow.to_owned(),
            role: TextRole::Faint,
        });
    }
    out
}

fn goal_segment(goal: &GoalFooter) -> Segment {
    let (label, role) = match goal.state {
        GoalState::Active => ("goal active", TextRole::Running),
        GoalState::Paused => ("goal active", TextRole::Waiting),
        GoalState::Done => ("goal achieved", TextRole::Done),
    };
    Segment::plain(SegmentKind::Goal, label, role)
}

pub fn goal_area(status: Rect, goal: Option<&GoalFooter>) -> Rect {
    let width = goal
        .map_or(0, |goal| {
            u16::try_from(measure(&goal_segment(goal).text())).unwrap_or(0)
        })
        .min(status.width);
    Rect::new(status.right() - width, status.y, width, status.height)
}

pub(crate) fn fit_end(text: &str, room: usize, overflow: &str) -> String {
    if measure(text) <= room {
        return text.to_string();
    }
    let mark_w = grapheme_width(overflow);
    if room < mark_w {
        let mut out = String::new();
        let mut used = 0;
        for grapheme in text.graphemes(true) {
            let width = grapheme_width(grapheme);
            if used + width > room {
                break;
            }
            out.push_str(grapheme);
            used += width;
        }
        return out;
    }
    let keep = room - mark_w;
    let mut out = String::new();
    let mut used = 0;
    for grapheme in text.graphemes(true) {
        let width = grapheme_width(grapheme);
        if used + width > keep {
            break;
        }
        out.push_str(grapheme);
        used += width;
    }
    out.push_str(overflow);
    out
}

pub fn status_line(input: &StatusInput<'_>, width: u16, theme: Theme) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let (right, segments): (Vec<_>, Vec<_>) = fitted_segments(input, width, theme)
        .into_iter()
        .partition(|segment| {
            matches!(
                segment.kind,
                SegmentKind::SystemCpu
                    | SegmentKind::SystemRam
                    | SegmentKind::SystemDisk
                    | SegmentKind::Goal
            )
        });
    if right.is_empty() {
        return clip_line(render_segments(&segments, theme), width, theme);
    }
    let right = render_segments(&right, theme);
    let right_width = measured(&right).min(usize::from(width));
    let room = usize::from(width).saturating_sub(right_width);
    if room <= 1 {
        return clip_line(right, width, theme);
    }
    let mut line = clip_line(
        render_segments(&segments, theme),
        u16::try_from(room - 1).unwrap_or(u16::MAX),
        theme,
    );
    let padding = room.saturating_sub(measured(&line));
    line.spans.push(Span::raw(" ".repeat(padding)));
    line.spans.extend(right.spans);
    clip_line(line, width, theme)
}

fn render_segments(segments: &[Segment], theme: Theme) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("  ", theme.style(TextRole::Faint)));
        }
        for part in &segment.parts {
            spans.push(Span::styled(part.text.clone(), theme.style(part.role)));
        }
    }
    Line::from(spans)
}

pub fn compact(value: u64) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    if value < 999_950 {
        return format!("{:.1}k", value as f64 / 1_000.0).replace(".0k", "k");
    }
    format!("{:.1}M", value as f64 / 1_000_000.0).replace(".0M", "M")
}

pub fn shorten(directory: &str, room: usize) -> String {
    shorten_with(directory, room, "…")
}

fn shorten_with(directory: &str, room: usize, overflow: &str) -> String {
    let clean = crate::sanitise::one_line(directory).replace('\t', " ");
    if measure(&clean) <= room {
        return clean;
    }
    if room == 0 {
        return String::new();
    }
    let sep = if clean.contains('\\') && !clean.contains('/') {
        '\\'
    } else {
        '/'
    };
    let parts: Vec<&str> = clean
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    let mut best = parts
        .last()
        .map_or_else(String::new, |part| (*part).to_string());
    if measure(&best) > room {
        return if room < measure(overflow) {
            String::new()
        } else {
            fit_end(&best, room, overflow)
        };
    }
    for part in parts.iter().rev().skip(1) {
        let candidate = format!("{part}{sep}{best}");
        if measure(&candidate) > room {
            break;
        }
        best = candidate;
    }
    best
}

pub fn duration(milliseconds: f64) -> String {
    if !milliseconds.is_finite() || milliseconds < 0.0 {
        return "0s".to_string();
    }
    let seconds = milliseconds / 1000.0;
    if seconds < 0.05 {
        return "0.0s".to_string();
    }
    if seconds < 10.0 {
        return format!("{seconds:.1}s");
    }
    let seconds = seconds.round() as u64;
    if seconds < 60 {
        return format!("{seconds}s");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes}m{:02}s", seconds % 60);
    }
    format!("{}h{:02}m", minutes / 60, minutes % 60)
}

pub fn prompt_lines(draft: &str, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let marker = format!("{} ", theme.arrow());
    let available = width.saturating_sub(u16::try_from(measure(&marker)).unwrap_or(1));
    let text = sanitise(draft);
    if text.is_empty() {
        return vec![Line::from(vec![
            Span::styled(
                marker,
                theme
                    .style(TextRole::ComposerMarker)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                theme.cursor().to_string(),
                theme
                    .style(TextRole::ComposerText)
                    .add_modifier(Modifier::BOLD),
            ),
        ])];
    }
    let mut lines = wrap_text(&text, available, theme.style(TextRole::ComposerText));
    let last = lines.len().saturating_sub(1);
    for (index, line) in lines.iter_mut().enumerate() {
        let prefix = if index == 0 {
            marker.clone()
        } else {
            "  ".to_string()
        };
        let mut spans = vec![Span::styled(
            prefix,
            theme
                .style(TextRole::ComposerMarker)
                .add_modifier(Modifier::BOLD),
        )];
        spans.append(&mut line.spans);
        if index == last {
            spans.push(Span::styled(
                theme.cursor().to_string(),
                theme
                    .style(TextRole::ComposerText)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        *line = Line::from(spans);
    }
    lines
}

pub fn border_notice(
    notice: &plasma_tui_core::Notice,
    room: u16,
    theme: Theme,
) -> Option<Line<'static>> {
    let text = theme
        .chrome_text(&crate::sanitise::one_line(&notice.text).replace('\t', " "))
        .into_owned();
    if room == 0 || text.is_empty() {
        return None;
    }
    let role = if notice.error {
        TextRole::FeedbackError
    } else {
        TextRole::Info
    };
    let mut line = clip_line(
        Line::from(Span::styled(text, theme.style(role))),
        room,
        theme,
    );
    line.spans.insert(0, Span::raw(" "));
    line.spans.push(Span::raw(" "));
    Some(line)
}

pub fn rule_line(width: u16, theme: Theme) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let border = theme.composer_border();
    if width == 1 {
        return Line::from(Span::styled(theme.rule(1), border));
    }
    let [left, right, _, _] = theme.corners();
    Line::from(Span::styled(
        format!("{left}{}{right}", theme.rule(width - 2)),
        border,
    ))
}

pub fn titled_rule(title: &str, width: u16, theme: Theme) -> Line<'static> {
    if width < 6 {
        return rule_line(width, theme);
    }
    let [left, right, _, _] = theme.corners();
    let title_room = usize::from(width - 5);
    let title = fit_end(
        &one_line(title).replace('\t', " "),
        title_room,
        theme.overflow(),
    );
    let rest = usize::from(width).saturating_sub(measure(&title) + 5);
    let border = theme.composer_border();
    Line::from(vec![
        Span::styled(format!("{left}{} ", theme.rule(1)), border),
        Span::styled(
            title,
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" {}{right}", theme.rule(u16::try_from(rest).unwrap_or(0))),
            border,
        ),
    ])
}

pub fn composer_bottom(width: u16, theme: Theme) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let border = theme.composer_border();
    if width == 1 {
        return Line::from(Span::styled(theme.rule(1), border));
    }
    let [_, _, left, right] = theme.corners();
    Line::from(Span::styled(
        format!("{left}{}{right}", theme.rule(width - 2)),
        border,
    ))
}

pub fn composer_row(line: &Line<'static>, width: u16, theme: Theme) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    if width < COMPOSER_INSET {
        return clip_line(line.clone(), width, theme);
    }
    let border = theme.composer_border();
    let inner = width - COMPOSER_INSET;
    if inner == 0 {
        return Line::from(Span::styled(
            format!("{}  {}", theme.vertical(), theme.vertical()),
            border,
        ));
    }
    let content = clip_line(line.clone(), inner, theme);
    let pad = usize::from(inner).saturating_sub(measured(&content));
    let mut spans = vec![Span::styled(format!("{} ", theme.vertical()), border)];
    spans.extend(content.spans);
    spans.push(Span::raw(" ".repeat(pad)));
    spans.push(Span::styled(format!(" {}", theme.vertical()), border));
    Line::from(spans)
}

pub fn latest_rule(below: usize, width: u16, theme: Theme) -> Line<'static> {
    if width == 0 {
        return Line::default();
    }
    let Some(label) = latest_label(below, width, theme) else {
        return clip_line(rule_line(width, theme), width, theme);
    };
    let [left, right, _, _] = theme.corners();
    let rest = width.saturating_sub(3 + measure(&label) as u16);
    let border = theme.composer_border();
    Line::from(vec![
        Span::styled(format!("{left}{}", theme.rule(1)), border),
        Span::styled(label, theme.style(TextRole::ComposerText)),
        Span::styled(format!("{}{right}", theme.rule(rest)), border),
    ])
}

pub fn latest_area(rule: Rect, below: usize, theme: Theme) -> Option<Rect> {
    if rule.height == 0 || below == 0 {
        return None;
    }
    let label = latest_label(below, rule.width, theme)?;
    Some(Rect::new(rule.x + 2, rule.y, measure(&label) as u16, 1))
}

fn latest_label(below: usize, width: u16, theme: Theme) -> Option<String> {
    [
        format!(" {} {below} rows below  latest (end) ", theme.down()),
        format!(" {below} rows below  latest "),
        " latest (end) ".to_string(),
        " latest ".to_string(),
        "end".to_string(),
    ]
    .into_iter()
    .find(|label| measure(label) + 3 <= usize::from(width))
}
