//! Live scrollable output stream viewer for a background shell command.
//!
//! Entering a background command from the anchored panel (click or Enter) or
//! `/tasks` opens this view over the session transcript so the operator can
//! read the full command, follow live output as it writes to the task log,
//! scroll through earlier output, stop the command, and press Esc (or click
//! the header) to return.

use crate::layout::{clip_line, duration, expand_tabs, wrap_text};
use crate::overlays;
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use crate::transcript::{elapsed_between, finished};
use plasma_protocol::{TaskInfo, TaskStatus};
use plasma_tui_core::TranscriptScroll;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::io::{Read, Seek, SeekFrom};
use std::time::SystemTime;

/// Maximum trailing bytes kept in memory from a background shell log file.
const MAX_LOG_BYTES: u64 = 512 * 1024;

/// State of an active background-shell output stream viewer.
#[derive(Debug, Clone)]
pub struct ShellView {
    pub task_id: String,
    pub scroll: TranscriptScroll,
    cached_path: Option<String>,
    cached_len: u64,
    cached_mtime: Option<SystemTime>,
    output: String,
    truncated_bytes: u64,
}

impl ShellView {
    pub fn new(task_id: String) -> Self {
        Self {
            task_id,
            scroll: TranscriptScroll::default(),
            cached_path: None,
            cached_len: 0,
            cached_mtime: None,
            output: String::new(),
            truncated_bytes: 0,
        }
    }

    /// Re-read the log tail only when the file path, size, or mtime changed.
    /// Returns `true` when the displayed output changed.
    pub fn refresh(&mut self, log_path: Option<&str>) -> bool {
        let Some(path) = log_path.filter(|p| !p.trim().is_empty()) else {
            let changed = !self.output.is_empty() || self.truncated_bytes > 0;
            self.cached_path = None;
            self.cached_len = 0;
            self.cached_mtime = None;
            self.output.clear();
            self.truncated_bytes = 0;
            return changed;
        };
        let Ok(meta) = std::fs::metadata(path) else {
            let changed = !self.output.is_empty() || self.truncated_bytes > 0;
            self.output.clear();
            self.truncated_bytes = 0;
            self.cached_len = 0;
            self.cached_mtime = None;
            return changed;
        };
        let len = meta.len();
        let mtime = meta.modified().ok();
        if self.cached_path.as_deref() == Some(path)
            && self.cached_len == len
            && self.cached_mtime == mtime
        {
            return false;
        }
        let (output, truncated) = read_log_tail(path, MAX_LOG_BYTES);
        let changed = self.output != output || self.truncated_bytes != truncated;
        self.cached_path = Some(path.to_owned());
        self.cached_len = len;
        self.cached_mtime = mtime;
        self.output = output;
        self.truncated_bytes = truncated;
        changed
    }

    pub fn output(&self) -> &str {
        &self.output
    }

    pub fn truncated_bytes(&self) -> u64 {
        self.truncated_bytes
    }

    /// Render the scrollable body using this viewer's cached output and scroll state.
    pub fn render_body(
        &mut self,
        task: Option<&TaskInfo>,
        now: f64,
        width: u16,
        height: usize,
        theme: Theme,
    ) -> Vec<Line<'static>> {
        body_lines(
            task,
            &self.task_id,
            &self.output,
            self.truncated_bytes,
            now,
            width,
            height,
            &mut self.scroll,
            theme,
        )
    }
}

/// Read up to the final `max_bytes` of `path`, discarding any partial first
/// line when reading from the middle of a large log.
pub fn read_log_tail(path: &str, max_bytes: u64) -> (String, u64) {
    let Ok(mut file) = std::fs::File::open(path) else {
        return (String::new(), 0);
    };
    let Ok(meta) = file.metadata() else {
        return (String::new(), 0);
    };
    let len = meta.len();
    let start = len.saturating_sub(max_bytes);
    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        return (String::new(), 0);
    }
    let mut buf = Vec::new();
    if file.take(max_bytes).read_to_end(&mut buf).is_err() {
        return (String::new(), 0);
    }
    if start > 0
        && let Some(pos) = buf.iter().position(|&b| b == b'\n')
    {
        let skipped = u64::try_from(pos + 1).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[pos + 1..]).into_owned();
        return (text, start.saturating_add(skipped));
    }
    (String::from_utf8_lossy(&buf).into_owned(), start)
}

/// The full command text of a background shell task, preferring untruncated
/// `description` over the 60-char `title`.
pub fn command_text(task: Option<&TaskInfo>, task_id: &str) -> String {
    if let Some(task) = task {
        if let Some(desc) = task
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return desc.to_owned();
        }
        if !task.title.trim().is_empty() {
            return task.title.trim().to_owned();
        }
    }
    task_id.to_owned()
}

/// Whether the viewed background shell task can currently be stopped.
pub fn stoppable(task: Option<&TaskInfo>) -> bool {
    task.is_some_and(|t| !finished(t.status))
}

fn status_parts(
    task: Option<&TaskInfo>,
    now: f64,
    theme: Theme,
) -> (&'static str, &'static str, TextRole) {
    match task.map(|t| t.status) {
        Some(TaskStatus::Running) => (
            theme.shell_activity(now),
            "running",
            TextRole::CommandPrompt,
        ),
        Some(TaskStatus::Waiting) => (theme.bullet(), "waiting", TextRole::Waiting),
        Some(TaskStatus::Completed) => (theme.check(), "done", TextRole::Done),
        Some(TaskStatus::Failed) => (theme.cross(), "failed", TextRole::Failed),
        Some(TaskStatus::TimedOut) => (theme.cross(), "timed out", TextRole::Failed),
        Some(TaskStatus::Cancelled) => (theme.cross(), "stopped", TextRole::Faint),
        Some(TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Blocked) => {
            (theme.dotted(), "queued", TextRole::Queued)
        }
        None => (theme.dotted(), "unknown", TextRole::Faint),
    }
}

/// Clickable top breadcrumb header bar for the command stream view.
pub fn header_line(
    task: Option<&TaskInfo>,
    task_id: &str,
    now: f64,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let (mark, status_label, status_role) = status_parts(task, now, theme);
    let title = task
        .map(|t| one_line(&t.title).replace('\t', " "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| one_line(task_id));
    let running =
        task.is_some_and(|t| matches!(t.status, TaskStatus::Running | TaskStatus::Waiting));
    let elapsed = task.and_then(|t| {
        let end = if running { Some(now) } else { t.time.completed };
        elapsed_between(t.time.started, end).map(|ms| duration(ms.min(3_599_940_000.0)))
    });
    let mut spans = vec![
        Span::raw(" "),
        Span::styled(
            format!("{} back", theme.left()),
            theme.style(TextRole::Faint),
        ),
        Span::styled("  ", theme.style(TextRole::Faint)),
        Span::styled(format!("{mark} "), theme.style(status_role)),
        Span::styled(
            "$ ",
            theme
                .style(TextRole::CommandPrompt)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            title,
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {status_label}"), theme.style(status_role)),
    ];
    if let Some(elapsed) = elapsed {
        spans.push(Span::styled(
            format!("  {elapsed}"),
            theme.style(TextRole::Faint),
        ));
    }
    clip_line(Line::from(spans), width, theme)
}

/// Render the scrollable body (full command + metadata + live output stream)
/// and slice it to `height` rows according to `scroll`.
#[expect(
    clippy::too_many_arguments,
    reason = "render helper takes explicit read-only inputs plus mutable scroll state"
)]
pub fn body_lines(
    task: Option<&TaskInfo>,
    task_id: &str,
    output: &str,
    truncated_bytes: u64,
    now: f64,
    width: u16,
    height: usize,
    scroll: &mut TranscriptScroll,
    theme: Theme,
) -> Vec<Line<'static>> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let inner = width.saturating_sub(2).max(1);
    let mut rows: Vec<Line<'static>> = Vec::new();

    // 1. Full untruncated command (multi-line safe, wrapped cleanly).
    let cmd = command_text(task, task_id);
    let cmd_width = inner.saturating_sub(2).max(1);
    for (idx, logical) in sanitise(&cmd).split('\n').enumerate() {
        let wrapped = wrap_text(logical, cmd_width, theme.style(TextRole::InlineCode));
        for (w_idx, mut line) in wrapped.into_iter().enumerate() {
            let lead = if idx == 0 && w_idx == 0 {
                Span::styled(
                    " $ ",
                    theme
                        .style(TextRole::CommandPrompt)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::raw("   ")
            };
            line.spans.insert(0, lead);
            rows.push(clip_line(line, width, theme));
        }
    }

    // 2. Compact metadata line (status, error if any, log path).
    let mut meta: Vec<Span<'static>> = vec![Span::raw(" ")];
    let (_, status_label, status_role) = status_parts(task, now, theme);
    meta.push(Span::styled(status_label, theme.style(status_role)));
    if let Some(err) = task
        .and_then(|t| t.error.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        meta.push(Span::styled(
            format!("  {}", one_line(err)),
            theme.style(TextRole::Failed),
        ));
    }
    if let Some(log) = task
        .and_then(|t| t.log.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        meta.push(Span::styled(
            format!("  log: {}", one_line(log)),
            theme.style(TextRole::Faint),
        ));
    }
    rows.push(clip_line(Line::from(meta), width, theme));

    // 3. Subtle separator rule between command header and output stream.
    rows.push(Line::from(vec![
        Span::raw(" "),
        Span::styled(theme.rule(inner), theme.style(TextRole::Faint)),
    ]));

    // 4. Omission notice if the log exceeded the in-memory tail window.
    if truncated_bytes > 0 {
        let kb = truncated_bytes.div_ceil(1024);
        rows.push(clip_line(
            Line::from(Span::styled(
                format!(" {} earlier {kb} KB omitted", theme.ellipsis()),
                theme.style(TextRole::Faint),
            )),
            width,
            theme,
        ));
    }

    // 5. Live output stream (or fallback status/result text when empty).
    let running =
        task.is_some_and(|t| matches!(t.status, TaskStatus::Running | TaskStatus::Waiting));
    let stream_text: Option<&str> = if !output.is_empty() {
        Some(output)
    } else if !running {
        task.and_then(|t| {
            t.result
                .as_deref()
                .or(t.error.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
    } else {
        None
    };

    if let Some(text) = stream_text {
        let clean = expand_tabs(&sanitise(text));
        let style = theme.style(TextRole::Primary);
        for logical in clean.trim_end_matches('\n').split('\n') {
            if logical.is_empty() {
                rows.push(Line::default());
                continue;
            }
            for mut line in wrap_text(logical, inner, style) {
                line.spans.insert(0, Span::raw(" "));
                rows.push(clip_line(line, width, theme));
            }
        }
    } else if running {
        rows.push(clip_line(
            Line::from(Span::styled(
                " waiting for output...",
                theme.style(TextRole::Faint),
            )),
            width,
            theme,
        ));
    } else {
        rows.push(clip_line(
            Line::from(Span::styled(" (no output)", theme.style(TextRole::Faint))),
            width,
            theme,
        ));
    }

    scroll.measure(rows.len(), height);
    let end = rows.len().saturating_sub(scroll.offset());
    let start = end.saturating_sub(height);
    rows[start..end].to_vec()
}

/// Bottom key-hint bar for the background command stream viewer.
pub fn footer_line(running: bool, following: bool, width: u16, theme: Theme) -> Line<'static> {
    let mut pairs = vec![
        (format!("{}{}", theme.up(), theme.down()), "scroll"),
        ("pgup/pgdn".to_owned(), "page"),
    ];
    if !following {
        pairs.push(("end".to_owned(), "follow"));
    } else if running {
        pairs.push(("live".to_owned(), "following"));
    }
    if running {
        pairs.push(("x".to_owned(), "stop"));
    }
    pairs.push(("esc".to_owned(), "back"));
    overlays::fit_key_hints(&pairs, width, theme)
}
