//! The one workflow line above the input rule: a status dot, the run's name,
//! a four-cell progress bar, the agent count and the run time.

use crate::sanitise::sanitise;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{LiveLine, elapsed_text, resume_in, token_count};
use ratatui::text::{Line, Span};

/// How many cells the progress bar occupies.
pub const BAR_CELLS: usize = 4;

/// Render the live workflow line. A waiting run's resume time or the
/// large-run warning replaces the run time.
pub fn line(live: &LiveLine, now: f64, theme: Theme) -> Line<'static> {
    let separator = theme.separator();
    let mut spans = vec![
        Span::styled(
            theme.dot().to_string(),
            theme.style(if live.failed {
                TextRole::Failed
            } else {
                TextRole::Done
            }),
        ),
        Span::raw(" "),
        Span::styled(sanitise(&live.name), theme.style(TextRole::Primary)),
        Span::raw(" "),
    ];
    spans.extend(bar(
        live.agents_done,
        live.agents_total,
        live.running,
        now,
        theme,
    ));
    spans.push(Span::styled(
        format!(
            " {separator} {}/{} agents {separator} ",
            live.agents_done, live.agents_total
        ),
        theme.style(TextRole::Faint),
    ));
    if let Some(resume_at) = live.resume_at {
        spans.push(Span::styled(
            format!(
                "waiting {separator} resumes in {}",
                resume_in(now, resume_at)
            ),
            theme.style(TextRole::FeedbackWarning),
        ));
    } else if let Some(warning) = &live.warning {
        spans.push(Span::styled(
            sanitise(warning),
            theme.style(TextRole::FeedbackWarning),
        ));
    } else {
        spans.push(Span::styled(
            elapsed_text(live.ended.unwrap_or(now) - live.started),
            theme.style(TextRole::Faint),
        ));
    }
    Line::from(spans)
}

/// Settled agents fill cells; a running run keeps one spinner cell moving.
pub fn bar(done: u32, total: u32, running: bool, now: f64, theme: Theme) -> Vec<Span<'static>> {
    let cells = BAR_CELLS;
    let measured = if total > 0 {
        (f64::from(done) / f64::from(total) * cells as f64).round() as usize
    } else {
        0
    };
    let filled = measured.min(if running { cells - 1 } else { cells });
    let spinning = if running { (cells - filled).min(1) } else { 0 };
    let rest = cells - filled - spinning;
    let mut spans = Vec::new();
    if filled > 0 {
        spans.push(Span::styled(
            theme.cell().repeat(filled),
            theme.style(TextRole::Done),
        ));
    }
    if spinning > 0 {
        spans.push(Span::styled(
            theme.spinner(now).to_string(),
            theme.style(TextRole::Done),
        ));
    }
    if rest > 0 {
        spans.push(Span::styled(
            theme.cell().repeat(rest),
            theme.style(TextRole::BarTrack),
        ));
    }
    spans
}

/// Compact token text used in agent rows.
pub fn tokens(count: u64) -> String {
    format!("{} tok", token_count(count))
}
