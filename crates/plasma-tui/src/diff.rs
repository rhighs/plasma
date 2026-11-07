//! Unified-diff rendering for file writes, edits and patches.
//!
//! The transcript shows a compact preview: changed lines only, hunks parted by
//! one faint row, bounded with an omission hint. An expanded call shows every
//! line. A removed line followed by its added replacement highlights the span
//! that changed between them.

use crate::layout::{clip_line, expand_tabs};
use crate::sanitise::sanitise;
use crate::theme::{TextRole, Theme};
use ratatui::text::{Line, Span};

/// How an omission hint offers the full rendering where clicks reach the
/// transcript.
pub const EXPAND_HINT: &str = "click to expand";

/// One parsed row of a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Added(String),
    Removed(String),
    Context(String),
    Hunk(String),
}

/// Parse a unified diff. File headers before the first hunk and the
/// `\ No newline at end of file` marker are dropped.
pub fn parse(patch: &str) -> Vec<DiffLine> {
    let mut started = false;
    patch
        .lines()
        .filter_map(|line| {
            if line.starts_with("@@") {
                started = true;
                return Some(DiffLine::Hunk(line.to_string()));
            }
            if !started || line.starts_with('\\') {
                return None;
            }
            Some(match line.split_at_checked(1) {
                Some(("+", rest)) => DiffLine::Added(rest.to_string()),
                Some(("-", rest)) => DiffLine::Removed(rest.to_string()),
                Some((_, rest)) => DiffLine::Context(rest.to_string()),
                None => DiffLine::Context(String::new()),
            })
        })
        .collect()
}

/// Render a diff. `compact` keeps only changed lines and draws one faint row
/// between hunks; `limit` caps the rows and names how many were left out,
/// with the [`EXPAND_HINT`] when `hint` is set.
pub fn render(
    patch: &str,
    compact: bool,
    limit: usize,
    hint: bool,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let parsed = parse(patch);
    let mut rows: Vec<&DiffLine> = Vec::new();
    for line in &parsed {
        match line {
            DiffLine::Context(_) if compact => {}
            DiffLine::Hunk(_) if compact && rows.is_empty() => {}
            line => rows.push(line),
        }
    }
    if compact {
        while matches!(rows.last(), Some(DiffLine::Hunk(_))) {
            rows.pop();
        }
    }
    let emphasis = emphasis(&rows);
    let total = rows.len();
    let mut lines: Vec<Line<'static>> = rows
        .iter()
        .zip(emphasis)
        .take(limit)
        .map(|(row, span)| row_line(row, span, compact, width, theme))
        .collect();
    if total > limit {
        lines.push(omitted(total - limit, hint, width, theme));
    }
    lines
}

/// The `… N more lines` hint, with `· click to expand` when `hint` is set.
pub fn omitted(count: usize, hint: bool, width: u16, theme: Theme) -> Line<'static> {
    let mut text = format!(
        "  {} {count} more line{}",
        theme.ellipsis(),
        if count == 1 { "" } else { "s" }
    );
    if hint {
        text.push_str(&format!(" {} {EXPAND_HINT}", theme.separator()));
    }
    clip_line(
        Line::from(Span::styled(text, theme.style(TextRole::Faint))),
        width,
        theme,
    )
}

fn row_line(
    row: &DiffLine,
    emphasis: Option<(usize, usize)>,
    compact: bool,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let (sign, text, role, strong) = match row {
        DiffLine::Added(text) => ("+", text, TextRole::DiffAdded, TextRole::DiffAddedEmphasis),
        DiffLine::Removed(text) => (
            "-",
            text,
            TextRole::DiffRemoved,
            TextRole::DiffRemovedEmphasis,
        ),
        DiffLine::Context(text) => (" ", text, TextRole::Dim, TextRole::Dim),
        DiffLine::Hunk(text) => {
            let label = if compact {
                format!("  {}", theme.ellipsis())
            } else {
                format!("  {}", sanitise(text))
            };
            return clip_line(
                Line::from(Span::styled(label, theme.style(TextRole::DiffHunk))),
                width,
                theme,
            );
        }
    };
    let text: Vec<char> = expand_tabs(&sanitise(text)).chars().collect();
    let mut spans = vec![Span::styled(format!("  {sign} "), theme.style(role))];
    match emphasis.filter(|(start, end)| start < end && *end <= text.len()) {
        Some((start, end)) => {
            let piece = |range: std::ops::Range<usize>| text[range].iter().collect::<String>();
            if start > 0 {
                spans.push(Span::styled(piece(0..start), theme.style(role)));
            }
            spans.push(Span::styled(piece(start..end), theme.style(strong)));
            if end < text.len() {
                spans.push(Span::styled(piece(end..text.len()), theme.style(role)));
            }
        }
        None => spans.push(Span::styled(
            text.iter().collect::<String>(),
            theme.style(role),
        )),
    }
    clip_line(Line::from(spans), width, theme)
}

/// The changed char span of every row: a run of removed lines followed by a
/// run of added lines pairs up in order, and each pair highlights what lies
/// between their common prefix and suffix. A pair with nothing in common
/// highlights nothing, since the whole line changed.
fn emphasis(rows: &[&DiffLine]) -> Vec<Option<(usize, usize)>> {
    let mut spans = vec![None; rows.len()];
    let mut index = 0;
    while index < rows.len() {
        let removed_start = index;
        while matches!(rows.get(index), Some(DiffLine::Removed(_))) {
            index += 1;
        }
        let added_start = index;
        while matches!(rows.get(index), Some(DiffLine::Added(_))) {
            index += 1;
        }
        if removed_start == added_start || added_start == index {
            index = index.max(removed_start + 1);
            continue;
        }
        for offset in 0..(added_start - removed_start).min(index - added_start) {
            let (Some(DiffLine::Removed(old)), Some(DiffLine::Added(new))) = (
                rows.get(removed_start + offset),
                rows.get(added_start + offset),
            ) else {
                continue;
            };
            let old: Vec<char> = expand_tabs(&sanitise(old)).chars().collect();
            let new: Vec<char> = expand_tabs(&sanitise(new)).chars().collect();
            let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
            let suffix = old[prefix..]
                .iter()
                .rev()
                .zip(new[prefix..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            if prefix + suffix == 0 {
                continue;
            }
            spans[removed_start + offset] = Some((prefix, old.len() - suffix));
            spans[added_start + offset] = Some((prefix, new.len() - suffix));
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::{DiffLine, parse, render};
    use crate::theme::{ColorTier, GlyphTier, TextRole, Theme};

    const PATCH: &str = "Index: a.rs\n===\n--- a.rs\n+++ a.rs\n@@ -1,3 +1,3 @@\n fn main() {\n-    let x = 1;\n+    let x = 42;\n }\n\\ No newline at end of file\n@@ -9,1 +9,2 @@\n+// tail\n";

    fn text(line: &ratatui::text::Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn parse_drops_headers_and_the_newline_marker() {
        let rows = parse(PATCH);
        assert_eq!(rows[0], DiffLine::Hunk("@@ -1,3 +1,3 @@".to_string()));
        assert_eq!(rows[1], DiffLine::Context("fn main() {".to_string()));
        assert_eq!(rows[2], DiffLine::Removed("    let x = 1;".to_string()));
        assert_eq!(rows[3], DiffLine::Added("    let x = 42;".to_string()));
        assert_eq!(rows.len(), 7);
    }

    #[test]
    fn the_compact_preview_keeps_changed_lines_and_parts_hunks() {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
        let lines: Vec<String> = render(PATCH, true, 8, false, 80, theme)
            .iter()
            .map(text)
            .collect();
        assert_eq!(
            lines,
            vec![
                "  -     let x = 1;",
                "  +     let x = 42;",
                "  …",
                "  + // tail"
            ]
        );
    }

    #[test]
    fn a_changed_pair_highlights_only_the_changed_span() {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
        let lines = render(PATCH, true, 8, false, 80, theme);
        let strong = |line: &ratatui::text::Line<'_>, role: TextRole| {
            line.spans
                .iter()
                .filter(|span| span.style == theme.style(role))
                .map(|span| span.content.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(strong(&lines[0], TextRole::DiffRemovedEmphasis), vec!["1"]);
        assert_eq!(strong(&lines[1], TextRole::DiffAddedEmphasis), vec!["42"]);
        assert!(
            strong(&lines[3], TextRole::DiffAddedEmphasis).is_empty(),
            "an unpaired added line has no emphasis"
        );
    }

    #[test]
    fn a_long_diff_names_the_omitted_lines_and_offers_a_click() {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
        let patch = format!(
            "@@ -1 +1,12 @@\n{}",
            (0..12)
                .map(|index| format!("+line {index}\n"))
                .collect::<String>()
        );
        let lines = render(&patch, true, 8, true, 80, theme);
        assert_eq!(lines.len(), 9);
        assert_eq!(text(&lines[8]), "  … 4 more lines · click to expand");
    }

    #[test]
    fn the_full_rendering_keeps_context_and_hunk_headers() {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
        let lines: Vec<String> = render(PATCH, false, 100, false, 80, theme)
            .iter()
            .map(text)
            .collect();
        assert_eq!(lines[0], "  @@ -1,3 +1,3 @@");
        assert_eq!(lines[1], "    fn main() {");
        assert_eq!(lines.len(), 7);
    }
}
