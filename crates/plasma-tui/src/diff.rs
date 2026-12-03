use crate::layout::{clip_line, expand_tabs};
use crate::sanitise::sanitise;
use crate::theme::{TextRole, Theme};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

const NO_NEWLINE: &str = "\\ No newline at end of file";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffLine {
    Added(String),
    Removed(String),
    Context(String),
    Hunk(String),
    NoNewline,
}

pub fn parse(patch: &str) -> Vec<DiffLine> {
    let mut started = false;
    let mut remaining: Option<(usize, usize)> = None;
    patch
        .lines()
        .filter_map(|line| {
            if line.starts_with("@@") {
                started = true;
                remaining = hunk_counts(line);
                return Some(DiffLine::Hunk(line.to_string()));
            }
            if line.starts_with("diff --git ") {
                started = false;
                remaining = None;
                return None;
            }
            let at_header = !started || remaining == Some((0, 0));
            if at_header && (line.starts_with("--- ") || line.starts_with("+++ ")) {
                started = false;
                remaining = None;
                return None;
            }
            if started && line == NO_NEWLINE {
                return Some(DiffLine::NoNewline);
            }
            if !started || line.starts_with('\\') {
                return None;
            }
            Some(match line.split_at_checked(1) {
                Some(("+", rest)) => {
                    if let Some((_, new_rem)) = &mut remaining {
                        *new_rem = new_rem.saturating_sub(1);
                    }
                    DiffLine::Added(rest.to_string())
                }
                Some(("-", rest)) => {
                    if let Some((old_rem, _)) = &mut remaining {
                        *old_rem = old_rem.saturating_sub(1);
                    }
                    DiffLine::Removed(rest.to_string())
                }
                Some((_, rest)) => {
                    if let Some((old_rem, new_rem)) = &mut remaining {
                        *old_rem = old_rem.saturating_sub(1);
                        *new_rem = new_rem.saturating_sub(1);
                    }
                    DiffLine::Context(rest.to_string())
                }
                None => {
                    if let Some((old_rem, new_rem)) = &mut remaining {
                        *old_rem = old_rem.saturating_sub(1);
                        *new_rem = new_rem.saturating_sub(1);
                    }
                    DiffLine::Context(String::new())
                }
            })
        })
        .collect()
}

fn hunk_counts(line: &str) -> Option<(usize, usize)> {
    let body = line.strip_prefix("@@ ")?.split(" @@").next()?;
    let mut parts = body.split_whitespace();
    let old = parse_hunk_count(parts.next()?.strip_prefix('-')?)?;
    let new = parse_hunk_count(parts.next()?.strip_prefix('+')?)?;
    Some((old, new))
}

fn parse_hunk_count(range: &str) -> Option<usize> {
    match range.split_once(',') {
        Some((_, count)) => count.parse().ok(),
        None => Some(1),
    }
}

pub fn render(
    patch: &str,
    compact: bool,
    limit: usize,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let parsed = parse(patch);
    let mut rows: Vec<&DiffLine> = Vec::new();
    for line in &parsed {
        match line {
            DiffLine::Context(_) | DiffLine::NoNewline if compact => {}
            DiffLine::Hunk(_)
                if compact
                    && (rows.is_empty() || matches!(rows.last(), Some(DiffLine::Hunk(_)))) => {}
            line => rows.push(line),
        }
    }
    if compact {
        while matches!(rows.last(), Some(DiffLine::Hunk(_))) {
            rows.pop();
        }
    }
    let total = rows.len();
    let visible = &rows[..total.min(limit)];
    let emphasis = emphasis(visible);
    let mut lines: Vec<Line<'static>> = visible
        .iter()
        .zip(emphasis)
        .map(|(row, span)| row_line(row, span, compact, width, theme))
        .collect();
    if total > limit {
        lines.push(omitted(total - limit, width, theme));
    }
    lines
}

pub fn omitted(count: usize, width: u16, theme: Theme) -> Line<'static> {
    let text = format!("  +{count} more line{}", if count == 1 { "" } else { "s" });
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
    let (sign, text, role, strong): (_, &str, _, _) = match row {
        DiffLine::Added(text) => ("+", text, TextRole::DiffAdded, TextRole::DiffAddedEmphasis),
        DiffLine::Removed(text) => (
            "-",
            text,
            TextRole::DiffRemoved,
            TextRole::DiffRemovedEmphasis,
        ),
        DiffLine::Context(text) => (" ", text, TextRole::Dim, TextRole::Dim),
        DiffLine::NoNewline => (
            "\\",
            "No newline at end of file",
            TextRole::Dim,
            TextRole::Dim,
        ),
        DiffLine::Hunk(text) => {
            let label = if compact {
                format!("  {}", theme.rule(3))
            } else {
                format!("  {}", sanitise(text).replace('\t', " "))
            };
            return clip_line(
                Line::from(Span::styled(label, theme.style(TextRole::DiffHunk))),
                width,
                theme,
            );
        }
    };
    let clean = expand_tabs(&sanitise(text));
    let graphemes: Vec<&str> = clean.graphemes(true).collect();
    let mut spans = vec![Span::styled(format!("  {sign} "), theme.style(role))];
    match emphasis.filter(|(start, end)| start < end && *end <= graphemes.len()) {
        Some((start, end)) => {
            let piece = |range: std::ops::Range<usize>| graphemes[range].concat();
            if start > 0 {
                spans.push(Span::styled(piece(0..start), theme.style(role)));
            }
            spans.push(Span::styled(piece(start..end), theme.style(strong)));
            if end < graphemes.len() {
                spans.push(Span::styled(piece(end..graphemes.len()), theme.style(role)));
            }
        }
        None => spans.push(Span::styled(clean, theme.style(role))),
    }
    clip_line(Line::from(spans), width, theme)
}

fn emphasis(rows: &[&DiffLine]) -> Vec<Option<(usize, usize)>> {
    let mut spans = vec![None; rows.len()];
    let mut index = 0;
    while index < rows.len() {
        let removed_start = index;
        while matches!(rows.get(index), Some(DiffLine::Removed(_))) {
            index += 1;
        }
        let removed_count = index - removed_start;
        if matches!(rows.get(index), Some(DiffLine::NoNewline)) {
            index += 1;
        }
        let added_start = index;
        while matches!(rows.get(index), Some(DiffLine::Added(_))) {
            index += 1;
        }
        if removed_count == 0 || added_start == index {
            index = index.max(removed_start + 1);
            continue;
        }
        for offset in 0..removed_count.min(index - added_start) {
            let (Some(DiffLine::Removed(old)), Some(DiffLine::Added(new))) = (
                rows.get(removed_start + offset),
                rows.get(added_start + offset),
            ) else {
                continue;
            };
            let old_clean = expand_tabs(&sanitise(old));
            let new_clean = expand_tabs(&sanitise(new));
            let old: Vec<&str> = old_clean.graphemes(true).collect();
            let new: Vec<&str> = new_clean.graphemes(true).collect();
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
    fn parse_drops_headers_and_the_full_rendering_keeps_hunks() {
        let rows = parse(PATCH);
        assert_eq!(rows[0], DiffLine::Hunk("@@ -1,3 +1,3 @@".to_string()));
        assert_eq!(rows[1], DiffLine::Context("fn main() {".to_string()));
        assert_eq!(rows[2], DiffLine::Removed("    let x = 1;".to_string()));
        assert_eq!(rows[3], DiffLine::Added("    let x = 42;".to_string()));
        assert_eq!(rows[5], DiffLine::NoNewline);
        assert_eq!(rows.len(), 8);
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let lines: Vec<String> = render(PATCH, false, 100, 80, theme)
            .iter()
            .map(text)
            .collect();
        assert_eq!(lines[0], "  @@ -1,3 +1,3 @@");
        assert_eq!(lines[5], "  \\ No newline at end of file");
        assert_eq!(lines.len(), 8);
    }

    #[test]
    fn expanded_diff_marks_the_side_without_a_final_newline() {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let marker = "\\ No newline at end of file";
        for (body, expected) in [
            (format!("-é\n{marker}\n+é"), ["- é", marker, "+ é"]),
            (format!("-é\n+é\n{marker}"), ["- é", "+ é", marker]),
        ] {
            let patch = format!("@@ -1 +1 @@\n{body}\n");
            let rows: Vec<_> = render(&patch, false, 100, 80, theme)
                .iter()
                .skip(1)
                .map(|line| text(line).trim_start().to_owned())
                .collect();
            assert_eq!(rows, expected);
        }
    }

    #[test]
    fn the_compact_preview_keeps_changed_lines_and_highlights_changed_spans() {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let lines: Vec<String> = render(PATCH, true, 8, 80, theme).iter().map(text).collect();
        assert_eq!(
            lines,
            vec![
                "  -     let x = 1;",
                "  +     let x = 42;",
                "  ───",
                "  + // tail"
            ]
        );
        let lines = render(PATCH, true, 8, 80, theme);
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
    fn a_long_diff_names_the_omitted_lines_without_click_hint() {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let patch = format!(
            "@@ -1 +1,12 @@\n{}",
            (0..12)
                .map(|index| format!("+line {index}\n"))
                .collect::<String>()
        );
        let lines = render(&patch, true, 8, 80, theme);
        assert_eq!(lines.len(), 9);
        assert_eq!(text(&lines[8]), "  +4 more lines");
    }

    #[test]
    fn hunk_body_lines_starting_with_double_sign_are_not_dropped_as_headers() {
        let patch = "\
--- a/a.sql
+++ b/a.sql
@@ -1,2 +1,2 @@
--- old note
+++ new note
 keep
--- a/b.sql
+++ b/b.sql
@@ -1,1 +1,1 @@
-a
+b
";
        assert_eq!(
            parse(patch),
            vec![
                DiffLine::Hunk("@@ -1,2 +1,2 @@".to_string()),
                DiffLine::Removed("-- old note".to_string()),
                DiffLine::Added("++ new note".to_string()),
                DiffLine::Context("keep".to_string()),
                DiffLine::Hunk("@@ -1,1 +1,1 @@".to_string()),
                DiffLine::Removed("a".to_string()),
                DiffLine::Added("b".to_string()),
            ]
        );
    }
}
