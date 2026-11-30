//! A pending permission inside the composer box.
//!
//! There is no auto-accept path: the only answers are the three numbered
//! choices (or their letter keys `a`, `s` and `d`), or escape, which rejects.

use crate::layout::{clip_line, wrap_spans};
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_protocol::PermissionRequest;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// The answers in key order: `(ordinal, label, shortcut, role)`.
const CHOICES: [(&str, &str, &str, TextRole); 3] = [
    ("1", "allow once", "a", TextRole::Done),
    ("2", "allow always", "s", TextRole::FormSelected),
    ("3", "reject", "d / esc", TextRole::Failed),
];

/// Number of choice rows at the bottom of [`lines`].
pub(crate) const CHOICE_COUNT: usize = CHOICES.len();

/// Compact single-line choice bar used when a short terminal leaves fewer than
/// four rows for the permission prompt.
pub(crate) fn compact_choices(width: u16, theme: Theme) -> Line<'static> {
    let items: [(&str, &str, TextRole); 3] = [
        ("1", "once", TextRole::Done),
        ("2", "always", TextRole::FormSelected),
        ("3", "reject", TextRole::Failed),
    ];
    let sep = if usize::from(width) >= 26 { "  " } else { " " };
    let mut spans = Vec::new();
    for (idx, (num, label, role)) in items.into_iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(sep));
        }
        spans.push(Span::styled(
            format!("{num} "),
            theme.style(role).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(label, theme.style(TextRole::FormOption)));
    }
    clip_line(Line::from(spans), width, theme)
}

/// The permission header, its resource/command preview, and the three direct
/// choices with inline keyboard shortcuts.
pub fn lines(request: &PermissionRequest, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let action = one_line(&request.action).replace('\t', " ");
    let mut header = vec![
        Span::styled(
            format!("{} ", theme.check()),
            theme.style(TextRole::Waiting).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            action.clone(),
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(message) = request
        .message
        .as_deref()
        .map(|m| one_line(m).replace('\t', " "))
        .filter(|m| !m.is_empty())
    {
        header.push(Span::styled(
            format!("  {message}"),
            theme.style(TextRole::Dim),
        ));
    }
    let mut lines = wrap_spans(&header, width);
    let resources = request
        .resources
        .iter()
        .map(|resource| one_line(resource).replace('\t', " "))
        .filter(|r| !r.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !resources.is_empty() {
        let preview = if action.eq_ignore_ascii_case("shell") {
            vec![
                Span::raw("  "),
                Span::styled("$ ", theme.style(TextRole::CommandPrompt)),
                Span::styled(resources, theme.style(TextRole::Primary)),
            ]
        } else {
            vec![
                Span::raw("  "),
                Span::styled(resources, theme.style(TextRole::Code)),
            ]
        };
        lines.extend(wrap_spans(&preview, width));
    }
    let label_width = if usize::from(width) >= 26 { 14 } else { 13 };
    for (num, label, shortcut, role) in CHOICES {
        lines.push(clip_line(
            Line::from(vec![
                Span::raw("  "),
                Span::styled(
                    format!("{num} "),
                    theme.style(role).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{label:<label_width$}"),
                    theme.style(TextRole::FormOption),
                ),
                Span::styled(shortcut, theme.style(TextRole::Faint)),
            ]),
            width,
            theme,
        ));
    }
    lines
}
