//! The workflow surfaces: the live line, the across-session list, the
//! workflow view with its agent cards, the save dialog and launch consent.
//!
//! The view follows Claude Code's `/workflows` dialog: states keep their
//! semantic hues and the selection takes its own role.

pub mod approve;
pub mod detail;
pub mod line;
pub mod list;
pub mod progress;
pub mod save;

use crate::overlays::{OverlayView, pad, scrolled};
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{AppState, WorkflowDialog};
use ratatui::text::{Line, Span};

/// Build the workflow overlay when a dialog or the workflow view owns it.
/// `None` leaves the list to the generic overlay renderer. `rows` is the
/// body the dialog may fill; the workflow view takes all of it.
pub fn overlay(state: &AppState, width: u16, rows: usize, theme: Theme) -> Option<OverlayView> {
    if let Some(dialog) = state.workflow.dialog() {
        return Some(match dialog {
            WorkflowDialog::Save(dialog) => {
                let mut lines = save::lines(dialog, theme);
                let footer = lines.pop();
                pad(&mut lines);
                OverlayView {
                    title: save::TITLE.to_string(),
                    lines,
                    footer,
                }
            }
            WorkflowDialog::Approval(dialog) => {
                let mut lines = approve::dialog_lines(dialog, width, theme);
                let footer = lines.pop();
                let (mut lines, overflow) = scrolled(lines, dialog.scroll);
                pad(&mut lines);
                OverlayView {
                    title: "launch workflow".to_string(),
                    lines,
                    footer: scroll_hint(footer, overflow, theme),
                }
            }
        });
    }
    let (lines, footer) = progress::view(state, width, rows, theme)?;
    Some(OverlayView {
        title: "workflow".to_string(),
        lines,
        footer: Some(footer),
    })
}

/// The largest scroll offset of the approval dialog or the agent card: the
/// start of its last full page.
pub fn scroll_limit(state: &AppState, width: u16, rows: usize, theme: Theme) -> usize {
    match state.workflow.dialog() {
        // The approval dialog's last line is its pinned footer.
        Some(WorkflowDialog::Approval(dialog)) => approve::dialog_lines(dialog, width, theme)
            .len()
            .saturating_sub(1)
            .saturating_sub(usize::from(crate::overlays::OVERLAY_ROWS)),
        Some(WorkflowDialog::Save(_)) => 0,
        None => progress::scroll_limit(state, width, rows, theme),
    }
}

/// Name the scroll keys on the pinned footer when the body overflows.
fn scroll_hint(
    footer: Option<Line<'static>>,
    overflow: bool,
    theme: Theme,
) -> Option<Line<'static>> {
    if !overflow {
        return footer;
    }
    let mut footer = footer.unwrap_or_default();
    footer.spans.push(Span::styled(
        format!(
            " {} {}{} pgup pgdn scroll",
            theme.separator(),
            theme.up(),
            theme.down()
        ),
        theme.style(TextRole::Faint),
    ));
    Some(footer)
}

/// Saved approvals, rendered by the generic overlay as a list with a revoke
/// hint appended when there is room.
pub fn approvals(
    state: &AppState,
    rows: &[plasma_tui_core::Row],
    selected: usize,
    width: u16,
    theme: Theme,
) -> Vec<ratatui::text::Line<'static>> {
    let project = state.location.directory().unwrap_or("no project");
    let mut lines = approve::list_lines(rows, selected, project, width, theme);
    lines.push(ratatui::text::Line::from(ratatui::text::Span::styled(
        format!("x revoke {} esc back", theme.separator()),
        theme.style(crate::theme::TextRole::Faint),
    )));
    lines
}
