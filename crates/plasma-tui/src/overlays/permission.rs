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

/// The answers in key order.
const CHOICES: [&str; 3] = ["allow once", "allow always", "reject"];

/// The permission header, its resources, the numbered answers and the hints.
pub fn lines(request: &PermissionRequest, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let mut header = vec![
        Span::styled(
            "! ".to_string(),
            theme.style(TextRole::Waiting).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            one_line(&request.action).replace('\t', " "),
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(message) = &request.message {
        header.push(Span::styled(
            format!("  {}", one_line(message).replace('\t', " ")),
            theme.style(TextRole::Dim),
        ));
    }
    let mut lines = wrap_spans(&header, width);
    let resources = request
        .resources
        .iter()
        .map(|resource| one_line(resource).replace('\t', " "))
        .collect::<Vec<_>>()
        .join(" ");
    if !resources.is_empty() {
        lines.extend(wrap_spans(
            &[Span::styled(
                format!("  {resources}"),
                theme.style(TextRole::Dim),
            )],
            width,
        ));
    }
    for (index, choice) in CHOICES.iter().enumerate() {
        lines.push(clip_line(
            Line::from(vec![
                Span::raw("    "),
                Span::styled(
                    format!("{}. ", index + 1),
                    theme.style(TextRole::FormOrdinal),
                ),
                Span::styled(*choice, theme.style(TextRole::FormOption)),
            ]),
            width,
            theme,
        ));
    }
    let hint = super::key_hints(
        &[
            "1/a allow".to_string(),
            "2/s always".to_string(),
            "3/d/esc reject".to_string(),
        ],
        theme,
    );
    lines.push(clip_line(
        Line::from(Span::styled(
            format!("  {hint}"),
            theme.style(TextRole::Faint),
        )),
        width,
        theme,
    ));
    lines
}
