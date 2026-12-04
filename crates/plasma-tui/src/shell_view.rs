use crate::layout::{clip_line, duration, expand_tabs, wrap_spans, wrap_text};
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

const MAX_LOG_BYTES: u64 = 512 * 1024;
const STAT_INTERVAL_MS: f64 = 200.0;

#[derive(Debug, Clone, PartialEq, Eq)]
struct WrappedKey {
    width: u16,
    output_rev: u64,
    truncated_bytes: u64,
    status: Option<TaskStatus>,
    command: String,
    error: Option<String>,
    log: Option<String>,
    fallback_result: Option<String>,
    theme: Theme,
}

#[derive(Debug, Clone)]
pub struct ShellView {
    pub task_id: String,
    pub scroll: TranscriptScroll,
    cached_path: Option<String>,
    cached_len: u64,
    cached_mtime: Option<SystemTime>,
    output: String,
    truncated_bytes: u64,
    output_rev: u64,
    last_stat_ms: f64,
    wrapped_key: Option<WrappedKey>,
    wrapped_rows: Vec<Line<'static>>,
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
            output_rev: 0,
            last_stat_ms: f64::NEG_INFINITY,
            wrapped_key: None,
            wrapped_rows: Vec::new(),
        }
    }

    pub fn refresh_throttled(&mut self, log_path: Option<&str>, now_ms: f64) -> bool {
        if now_ms >= self.last_stat_ms && (now_ms - self.last_stat_ms) < STAT_INTERVAL_MS {
            return false;
        }
        self.last_stat_ms = now_ms;
        self.refresh(log_path)
    }

    pub fn refresh(&mut self, log_path: Option<&str>) -> bool {
        let Some(path) = log_path.filter(|p| !p.trim().is_empty()) else {
            let changed = !self.output.is_empty() || self.truncated_bytes > 0;
            self.cached_path = None;
            self.cached_len = 0;
            self.cached_mtime = None;
            self.output.clear();
            self.truncated_bytes = 0;
            if changed {
                self.output_rev = self.output_rev.wrapping_add(1);
            }
            return changed;
        };
        let Ok(meta) = std::fs::metadata(path) else {
            let changed = !self.output.is_empty() || self.truncated_bytes > 0;
            self.output.clear();
            self.truncated_bytes = 0;
            self.cached_len = 0;
            self.cached_mtime = None;
            if changed {
                self.output_rev = self.output_rev.wrapping_add(1);
            }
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
        self.refresh_from_log(path, len, mtime, read_log_tail)
    }

    fn refresh_from_log(
        &mut self,
        path: &str,
        len: u64,
        mtime: Option<SystemTime>,
        reader: impl FnOnce(&str, u64) -> std::io::Result<(String, u64)>,
    ) -> bool {
        let Ok((output, truncated)) = reader(path, MAX_LOG_BYTES) else {
            return false;
        };
        let changed = self.output != output || self.truncated_bytes != truncated;
        self.cached_path = Some(path.to_owned());
        self.cached_len = len;
        self.cached_mtime = mtime;
        self.output = output;
        self.truncated_bytes = truncated;
        if changed {
            self.output_rev = self.output_rev.wrapping_add(1);
        }
        changed
    }

    pub fn output(&self) -> &str {
        &self.output
    }

    pub fn truncated_bytes(&self) -> u64 {
        self.truncated_bytes
    }

    pub fn render_body(
        &mut self,
        task: Option<&TaskInfo>,
        now: f64,
        width: u16,
        height: usize,
        theme: Theme,
    ) -> Vec<Line<'static>> {
        if width == 0 || height == 0 {
            return Vec::new();
        }
        let fallback_result = if self.output.is_empty() {
            task.and_then(|t| t.result.clone())
        } else {
            None
        };
        let key = WrappedKey {
            width,
            output_rev: self.output_rev,
            truncated_bytes: self.truncated_bytes,
            status: task.map(|t| t.status),
            command: command_text(task, &self.task_id),
            error: task.and_then(|t| t.error.clone()),
            log: task.and_then(|t| t.log.clone()),
            fallback_result,
            theme,
        };
        if self.wrapped_key.as_ref() != Some(&key) {
            self.wrapped_rows = build_body_rows(
                task,
                &self.task_id,
                &self.output,
                self.truncated_bytes,
                now,
                width,
                theme,
            );
            self.wrapped_key = Some(key);
        }
        self.scroll.measure(self.wrapped_rows.len(), height);
        let end = self.wrapped_rows.len().saturating_sub(self.scroll.offset());
        let start = end.saturating_sub(height);
        self.wrapped_rows[start..end].to_vec()
    }
}

pub fn read_log_tail(path: &str, max_bytes: u64) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(max_bytes);
    if start > 0 {
        file.seek(SeekFrom::Start(start))?;
    }
    let mut buf = Vec::new();
    file.take(max_bytes).read_to_end(&mut buf)?;
    if start > 0
        && let Some(pos) = buf.iter().position(|&b| b == b'\n')
    {
        let skipped = u64::try_from(pos + 1).unwrap_or(0);
        let text = String::from_utf8_lossy(&buf[pos + 1..]).into_owned();
        return Ok((text, start.saturating_add(skipped)));
    }
    Ok((String::from_utf8_lossy(&buf).into_owned(), start))
}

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

pub fn live(task: Option<&TaskInfo>) -> bool {
    task.is_some_and(|t| matches!(t.status, TaskStatus::Running | TaskStatus::Waiting))
}

pub fn queued(task: Option<&TaskInfo>) -> bool {
    task.is_some_and(|t| {
        matches!(
            t.status,
            TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Blocked
        )
    })
}

pub fn stoppable(task: Option<&TaskInfo>) -> bool {
    task.is_some_and(|t| !finished(t.status))
}

fn status_parts(
    task: Option<&TaskInfo>,
    now: f64,
    theme: Theme,
) -> (&'static str, &'static str, TextRole) {
    match task.map(|t| t.status) {
        Some(TaskStatus::Running) => (theme.spinner(now), "running", TextRole::CommandPrompt),
        Some(TaskStatus::Waiting) => (theme.bullet(), "waiting", TextRole::Waiting),
        Some(TaskStatus::Completed) => (theme.check(), "done", TextRole::Done),
        Some(TaskStatus::Failed) => (theme.cross(), "failed", TextRole::Failed),
        Some(TaskStatus::TimedOut) => (theme.cross(), "timed out", TextRole::Failed),
        Some(TaskStatus::Cancelled) => (theme.cross(), "stopped", TextRole::Faint),
        Some(TaskStatus::Pending | TaskStatus::Ready | TaskStatus::Blocked) => {
            (theme.dotted(), "queued", TextRole::Waiting)
        }
        None => (theme.dotted(), "unknown", TextRole::Faint),
    }
}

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
    let is_live = live(task);
    let is_queued = queued(task);
    let elapsed = task.and_then(|t| {
        let start = if is_queued {
            t.time
                .started
                .or((t.time.created > 0.0).then_some(t.time.created))
        } else {
            t.time.started
        };
        let end = if is_live || is_queued {
            Some(now)
        } else {
            t.time.completed
        };
        elapsed_between(start, end).map(|ms| duration(ms.min(3_599_940_000.0)))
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
    let rows = build_body_rows(task, task_id, output, truncated_bytes, now, width, theme);
    scroll.measure(rows.len(), height);
    let end = rows.len().saturating_sub(scroll.offset());
    let start = end.saturating_sub(height);
    rows[start..end].to_vec()
}

fn build_body_rows(
    task: Option<&TaskInfo>,
    task_id: &str,
    output: &str,
    truncated_bytes: u64,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let inner = width.saturating_sub(2).max(1);
    let mut rows: Vec<Line<'static>> = Vec::new();

    let cmd = command_text(task, task_id);
    let cmd_width = inner.saturating_sub(2).max(1);
    for (idx, mut line) in wrap_text(&cmd, cmd_width, theme.style(TextRole::InlineCode))
        .into_iter()
        .enumerate()
    {
        let lead = if idx == 0 {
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

    rows.push(clip_line(
        Line::from(vec![
            Span::raw(" "),
            Span::styled(theme.rule(inner), theme.style(TextRole::Faint)),
        ]),
        width,
        theme,
    ));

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

    let is_live = live(task);
    let is_queued = queued(task);
    let stream_text: Option<&str> = if !output.is_empty() {
        Some(output)
    } else if !is_live && !is_queued {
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
            for mut line in wrap_spans(&[Span::styled(logical.to_string(), style)], inner) {
                line.spans.insert(0, Span::raw(" "));
                rows.push(clip_line(line, width, theme));
            }
        }
    } else if is_queued {
        rows.push(clip_line(
            Line::from(Span::styled(
                format!(
                    " queued for resources {} waiting to start...",
                    theme.range()
                ),
                theme.style(TextRole::Waiting),
            )),
            width,
            theme,
        ));
    } else if is_live {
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

    rows
}

pub fn footer_line(running: bool, following: bool, width: u16, theme: Theme) -> Line<'static> {
    footer_line_for(running, running, following, width, theme)
}

pub fn footer_line_for(
    is_live: bool,
    can_stop: bool,
    following: bool,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let mut pairs = vec![
        (format!("{}{}", theme.up(), theme.down()), "scroll"),
        ("pgup/pgdn".to_owned(), "page"),
    ];
    if !following {
        pairs.push(("end".to_owned(), "follow"));
    } else if is_live {
        pairs.push(("live".to_owned(), "following"));
    }
    if can_stop {
        pairs.push(("x".to_owned(), "stop"));
    }
    pairs.push(("esc".to_owned(), "back"));
    overlays::fit_key_hints(&pairs, width, theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_log_read_keeps_output_and_allows_retry_with_same_metadata() {
        let mut view = ShellView::new("task".into());
        let mtime = Some(SystemTime::UNIX_EPOCH);
        view.output = "last good output".into();
        view.cached_path = Some("previous-log".into());
        view.cached_len = 8;
        view.cached_mtime = mtime;

        assert!(!view.refresh_from_log("log", 12, mtime, |_, _| {
            Err(std::io::Error::other("temporary read failure"))
        }));
        assert_eq!(view.output(), "last good output");
        assert_eq!(view.cached_path.as_deref(), Some("previous-log"));
        assert_eq!(view.cached_len, 8);

        assert!(view.refresh_from_log("log", 12, mtime, |_, _| {
            Ok(("recovered output".into(), 0))
        }));
        assert_eq!(view.output(), "recovered output");
    }
}
