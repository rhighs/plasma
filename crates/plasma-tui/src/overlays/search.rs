use std::ops::Range;

use plasma_tui_core::{
    AppState,
    search::{Document, Search},
};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    layout::{clip_line, expand_tabs_from, wrap_spans, wrap_text},
    sanitise::sanitise,
    theme::{TextRole, Theme},
};

use super::OverlayView;

pub(super) fn view(state: &AppState, width: u16, rows: usize, theme: Theme) -> OverlayView {
    let query = state
        .overlays
        .top_surface()
        .map_or("", |surface| surface.filter());
    let mut lines = Vec::new();
    let mut title = "search retained history".to_string();
    if let Some(search) = &state.search {
        if query.is_empty() {
            lines.extend(wrap_text(
                "type a literal search. only retained history is searched.",
                width,
                theme.style(TextRole::Faint),
            ));
        } else if let Some(doc) = search.document() {
            let wrapped = match (search.wrapped, search.selected) {
                (false, _) => "",
                (true, 0) => "  wrapped to first match",
                (true, _) => "  wrapped to last match",
            };
            title = format!(
                "search {} / {}  {}{wrapped}",
                search.selected + 1,
                search.matches.len(),
                doc.title
            );
            let text = wrap_spans(&spans(search, doc, theme), width);
            let room = rows.max(1);
            let current = theme.style(TextRole::MatchCurrent);
            let at = text
                .iter()
                .position(|line| line.spans.iter().any(|span| span.style == current))
                .unwrap_or(0);
            let offset = at
                .saturating_sub(room / 3)
                .saturating_add_signed(search.scroll)
                .min(text.len().saturating_sub(room));
            lines.extend(text.into_iter().skip(offset));
        } else {
            lines.extend(wrap_text(
                "no matching retained history.",
                width,
                theme.style(TextRole::Faint),
            ));
        }
    }
    lines.truncate(rows);
    let mut parts = vec![
        format!("{}{} match", theme.up(), theme.down()),
        "pgup/pgdn scroll".to_string(),
    ];
    if state.screen == plasma_tui_core::ScreenMode::Fullscreen {
        parts.insert(1, "enter jump".to_string());
    }
    parts.push("esc close".to_string());
    let hint = super::key_hints(&parts, theme);
    OverlayView {
        title,
        lines,
        footer: Some(clip_line(
            Line::styled(hint, theme.style(TextRole::Faint)),
            width,
            theme,
        )),
    }
}

/// The document text with every hit of the document styled, tabs expanded and
/// terminal control removed.
fn spans(search: &Search, doc: &Document, theme: Theme) -> Vec<Span<'static>> {
    let bounds: Vec<usize> = doc
        .text
        .grapheme_indices(true)
        .map(|(at, _)| at)
        .chain([doc.text.len()])
        .collect();
    let mut out = Vec::new();
    let mut column = 0usize;
    let mut push = |text: Option<&str>, role: TextRole| {
        let clean = expand_tabs_from(&sanitise(text.unwrap_or_default()), &mut column);
        if !clean.is_empty() {
            out.push(Span::styled(clean, theme.style(role)));
        }
    };
    let mut at = 0usize;
    for (idx, anchor) in search.matches.iter().enumerate() {
        if anchor.block != doc.id {
            continue;
        }
        let hit = snap(&bounds, &anchor.bytes);
        let start = hit.start.max(at);
        if start >= hit.end {
            continue;
        }
        push(doc.text.get(at..start), TextRole::Primary);
        let role = if idx == search.selected {
            TextRole::MatchCurrent
        } else {
            TextRole::Match
        };
        push(doc.text.get(start..hit.end), role);
        at = hit.end;
    }
    push(doc.text.get(at..), TextRole::Primary);
    out
}

/// `range` widened to whole grapheme clusters, so a highlight never splits an
/// accent from its letter.
fn snap(bounds: &[usize], range: &Range<usize>) -> Range<usize> {
    let start = bounds
        .partition_point(|b| *b <= range.start)
        .saturating_sub(1);
    let end = bounds.partition_point(|b| *b < range.end);
    let from = bounds.get(start).copied().unwrap_or(range.start);
    let to = bounds.get(end).copied().unwrap_or(range.end);
    from..to
}
