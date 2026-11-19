//! Launch consent and the saved-approval list.

use crate::layout::wrap_text;
use crate::overlays::row_line;
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{ApprovalDialog, Row};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// The launch dialog: phases and the whole raw script, then one footer row
/// with the digest and the three answers. The body scrolls; the footer stays.
pub fn dialog_lines(dialog: &ApprovalDialog, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from(vec![
            Span::styled("launch ", theme.style(TextRole::Faint)),
            Span::styled(
                sanitise(&dialog.workflow),
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(Span::styled(
            sanitise(&dialog.project),
            theme.style(TextRole::Faint),
        )),
    ];
    if let Some(input) = &dialog.input {
        lines.extend(wrap_text(
            &format!("input: {}", sanitise(input)),
            width,
            theme.style(TextRole::Faint),
        ));
    }
    if dialog.phases.is_empty() {
        lines.push(Line::from(Span::styled(
            "no declared phases",
            theme.style(TextRole::Faint),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            "phases",
            theme.style(TextRole::Faint),
        )));
        for (index, phase) in dialog.phases.iter().enumerate() {
            let mut spans = vec![
                Span::styled(
                    format!("{:02} ", index + 1),
                    theme.phase_style(index).add_modifier(Modifier::BOLD),
                ),
                Span::styled(sanitise(&phase.title), theme.phase_style(index)),
            ];
            if let Some(detail) = &phase.detail {
                spans.push(Span::styled(
                    format!(" · {}", one_line(detail)),
                    theme.style(TextRole::Faint),
                ));
            }
            lines.push(Line::from(spans));
        }
    }
    match (&dialog.script, &dialog.script_error) {
        (Some(script), _) => {
            lines.push(Line::from(Span::styled(
                "script",
                theme.style(TextRole::Faint),
            )));
            // The whole script: an `always` answer approves exactly this text.
            for row in script.lines() {
                lines.extend(wrap_text(
                    &sanitise(row),
                    width,
                    theme.style(TextRole::Code),
                ));
            }
        }
        (None, Some(error)) => lines.push(Line::from(Span::styled(
            format!("script unavailable: {}", one_line(error)),
            theme.style(TextRole::Failed),
        ))),
        (None, None) => lines.push(Line::from(Span::styled(
            "built-in workflow; no script file",
            theme.style(TextRole::Faint),
        ))),
    }
    lines.push(Line::from(Span::styled(
        format!(
            "digest {} · o once · a always · d deny",
            &dialog.digest[..8.min(dialog.digest.len())]
        ),
        theme.style(TextRole::Faint),
    )));
    lines
}

/// Saved approvals for the project, with the revoke key in the row detail.
pub fn list_lines(
    rows: &[Row],
    selected: usize,
    project: &str,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            row_line(
                row,
                index == selected,
                Some(format!(" · {project}")),
                width,
                theme,
            )
        })
        .collect()
}
