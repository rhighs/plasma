use crate::{
    layout, sanitise,
    theme::{TextRole, Theme},
};
use ratatui::text::{Line, Span};
use serde::Deserialize;
use std::{fs, io::Read, path::Path, time::SystemTime};

#[derive(Default, PartialEq, Eq, Debug)]
pub(crate) struct Monitors {
    count: usize,
    name: String,
    detail: String,
}

fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn notification(path: &Path) -> Option<(SystemTime, String)> {
    #[derive(Deserialize)]
    struct Status {
        detail: String,
    }
    const LIMIT: u64 = 8192;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let time = file.metadata().ok()?.modified().ok()?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    let status: Status = serde_json::from_slice(&bytes).ok()?;
    let detail = sanitise::one_line(&status.detail);
    (!detail.is_empty()).then(|| (time, layout::fit_end(&detail, 160, "...")))
}

pub(crate) async fn poll(
    data: Option<&Path>,
    session: Option<String>,
    delay: std::time::Duration,
) -> Monitors {
    let dir = data
        .zip(session)
        .and_then(|(base, sid)| valid_name(&sid).then(|| base.join("monitors").join(sid)));
    let Some(dir) = dir else {
        return std::future::pending().await;
    };
    tokio::time::sleep(delay).await;
    tokio::task::spawn_blocking(move || Monitors::read(&dir))
        .await
        .unwrap_or_default()
}

impl Monitors {
    pub(crate) fn read(data_dir: &Path) -> Self {
        let mut jobs = Self::default();
        let Ok(entries) = fs::read_dir(data_dir) else {
            return jobs;
        };
        let mut latest = None;
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !valid_name(&name) || !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            jobs.count += 1;
            if latest.is_none() && (jobs.name.is_empty() || name < jobs.name) {
                jobs.name.clone_from(&name);
            }
            if let Some((time, detail)) = notification(&entry.path().join("status.json"))
                && latest.is_none_or(|prev| time > prev || (time == prev && name < jobs.name))
            {
                latest = Some(time);
                jobs.name = name;
                jobs.detail = detail;
            }
        }
        jobs
    }

    pub(crate) fn enabled(&self) -> bool {
        self.count > 0
    }

    pub(crate) fn footer(
        &self,
        mut input: layout::StatusInput<'_>,
        width: u16,
        theme: Theme,
    ) -> Line<'static> {
        if !self.enabled() {
            return layout::status_line(&input, width, theme);
        }
        let shells = std::mem::take(&mut input.bg_shells);
        let bg = if shells > 0 {
            format!("{shells} bg  ")
        } else {
            String::new()
        };
        let plural = if self.count == 1 { "" } else { "s" };
        let counts = format!("{bg}{} monitor{plural}", self.count);
        let budget = width.saturating_sub(width / 3).max(32).min(width);
        let room = usize::from(budget).saturating_sub(counts.len() + 1);
        let mut text = layout::fit_end(&counts, usize::from(budget), theme.overflow());
        if room > 0 {
            let name_room = if self.detail.is_empty() {
                room
            } else {
                (room / 2).max(8).min(room)
            };
            let name = layout::fit_end(&self.name, name_room, theme.overflow());
            text.push(' ');
            text.push_str(&name);
            let detail_room = room.saturating_sub(layout::measure(&name) + 2);
            if detail_room > 0 && !self.detail.is_empty() {
                text.push_str(": ");
                text.push_str(&layout::fit_end(
                    &self.detail,
                    detail_room,
                    theme.overflow(),
                ));
            }
        }
        let mut line = Line::from(Span::styled(text, theme.style(TextRole::Waiting)));
        let used = u16::try_from(layout::measured(&line)).unwrap_or(width);
        let room = width.saturating_sub(used.saturating_add(2));
        if room > 0 {
            line.spans.push(Span::raw("  "));
            line.spans
                .extend(layout::status_line(&input, room, theme).spans);
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io, time::Duration};

    #[test]
    fn enabled_directories_count_without_a_notification() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("monitors");
        assert!(!Monitors::read(&root).enabled());
        fs::create_dir(&root)?;
        for name in ["z", "A-1_x", ".temp", "-bad", "a.b", &"a".repeat(65)] {
            fs::create_dir(root.join(name))?;
        }
        fs::write(root.join("A-1_x/status.json"), "not json")?;
        fs::write(root.join("file"), "")?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("z"), root.join("link"))?;
        let jobs = Monitors::read(&root);
        assert_eq!(
            (jobs.count, jobs.name.as_str(), jobs.detail.as_str()),
            (2, "A-1_x", "")
        );
        Ok(())
    }

    #[test]
    fn newest_nonempty_status_wins_by_file_mtime_and_disappears_on_removal() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("monitors");
        for (name, age, detail) in [
            ("a", 100, "old"),
            ("z", 200, "ok\n\x1b[31mlive\u{202e}"),
            ("b", 300, ""),
        ] {
            let job = root.join(name);
            fs::create_dir_all(&job)?;
            let path = job.join("status.json");
            fs::write(&path, serde_json::json!({"detail":detail}).to_string())?;
            fs::File::options()
                .write(true)
                .open(path)?
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(age))?;
        }
        let latest = Monitors::read(&root);
        assert_eq!(
            (latest.count, latest.name.as_str(), latest.detail.as_str()),
            (3, "z", "ok live")
        );
        fs::remove_file(root.join("z/status.json"))?;
        fs::remove_dir(root.join("z"))?;
        let latest = Monitors::read(&root);
        assert_eq!((latest.count, latest.detail.as_str()), (2, "old"));
        Ok(())
    }

    #[tokio::test]
    async fn footer_reads_only_its_session() -> io::Result<()> {
        let data = tempfile::tempdir()?;
        fs::create_dir_all(data.path().join("monitors/ses_other/private"))?;
        let poll_session = |id: &str| poll(Some(data.path()), Some(id.to_owned()), Duration::ZERO);
        assert!(!poll_session("ses_here").await.enabled());
        assert_eq!(poll_session("ses_other").await.name, "private");
        Ok(())
    }

    #[test]
    fn monitor_footer_preserves_shell_count_and_clips_to_terminal_cells() {
        let jobs = Monitors {
            count: 2,
            name: "watch".into(),
            detail: "\u{754c}".repeat(100),
        };
        for width in [0, 1, 16, 24, 40, 100] {
            let input = layout::StatusInput {
                bg_shells: 3,
                model: Some("opus"),
                ..Default::default()
            };
            let line = jobs.footer(input, width, Theme::default());
            assert!(layout::measured(&line) <= width.into());
            let text = line.to_string();
            if width >= 16 {
                assert!(text.starts_with("3 bg  2 monitors"), "{text}");
            }
            if width >= 40 {
                assert!(text.contains("watch: \u{754c}"), "{text}");
            }
            if width == 100 {
                assert!(text.contains("opus"), "{text}");
            }
        }
    }
}
