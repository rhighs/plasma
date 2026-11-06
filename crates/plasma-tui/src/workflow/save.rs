//! The save dialog: a name, defaulting to the script's own, and a scope.
//!
//! The server owns the destination and the copy, including the refusal to
//! write through a symlink; the dialog shows its error.

use crate::sanitise::sanitise;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{SaveDialog, SaveScope, slug};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// The dialog's title on the composer edge.
pub const TITLE: &str = "Save dynamic workflow";

/// Build the save dialog; the last line is its key hint.
pub fn lines(dialog: &SaveDialog, theme: Theme) -> Vec<Line<'static>> {
    let name = slug(&dialog.name);
    let extension = dialog.extension;
    let destination = match dialog.scope {
        SaveScope::Project => format!("Project scope · .plasma/workflows/{name}{extension}"),
        SaveScope::Personal => {
            format!("User scope · ~/.config/plasma/workflows/{name}{extension}")
        }
    };
    let mut lines = vec![
        Line::from(Span::styled(destination, theme.style(TextRole::Faint))),
        Line::default(),
        Line::from(Span::styled(
            "Save as:",
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled(
                format!("{} ", theme.pointer()),
                theme.style(TextRole::FormSelected),
            ),
            Span::styled(sanitise(&dialog.name), theme.style(TextRole::FormText)),
            Span::styled(theme.cursor().to_string(), theme.style(TextRole::FormText)),
        ]),
    ];
    if let Some(error) = &dialog.error {
        let role = if dialog.overwrite {
            TextRole::FeedbackWarning
        } else {
            TextRole::FeedbackError
        };
        lines.push(Line::from(Span::styled(sanitise(error), theme.style(role))));
    }
    lines.push(Line::from(Span::styled(
        format!(
            "enter {} {separator} tab toggle scope {separator} esc cancel",
            if dialog.overwrite {
                "overwrite"
            } else {
                "save"
            },
            separator = theme.separator()
        ),
        theme.style(TextRole::Faint).add_modifier(Modifier::ITALIC),
    )));
    lines
}
