use std::future::Future;
use std::io::SeekFrom;
use std::time::Duration;

use plasma_tools::{Ctx, Error as ToolError, Output};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;

use crate::notify::note_of;
use crate::task::Task;
use crate::{Kernel, id, now};

type ToolResult = Result<Output, ToolError>;

#[cfg(test)]
tokio::task_local! {
    pub(crate) static BEFORE_DELETE_RUN: Box<dyn Fn() + Send + Sync>;
}

const SLEEP_MSG: &str = "not run: do not sleep to wait for a background task; you will be notified when it finishes. To wait now, call shell with wait: <seconds>.";
const WAIT_MAX: u64 = 600;
const POLL: Duration = Duration::from_millis(50);
const TAIL_LINES: usize = 40;
const TAIL_BYTES: usize = 4000;
const READ_TAIL_CAP: u64 = 64 * 1024;

async fn read_log_tail(path: &str) -> Vec<u8> {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata().await else {
        return Vec::new();
    };
    let len = meta.len();
    let start = len.saturating_sub(READ_TAIL_CAP);
    if start > 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    let _ = file.take(READ_TAIL_CAP).read_to_end(&mut buf).await;
    buf
}

fn tail_of(log: &[u8]) -> String {
    let log = String::from_utf8_lossy(log);
    let lines: Vec<&str> = log.lines().collect();
    let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    let mut cut = tail.len().saturating_sub(TAIL_BYTES);
    while !tail.is_char_boundary(cut) {
        cut += 1;
    }
    tail[cut..].to_owned()
}

fn title(cmd: &str) -> String {
    let line = cmd.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(60) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.to_owned(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Launch {
    Detached,
    Handoff,
}

impl Kernel {
    pub(crate) fn shell_guard(&self, sid: &str, input: &Value) -> Option<ToolError> {
        let cmd = input.get("command")?.as_str()?;
        let secs = plasma_tools::sleep_secs(cmd)?;
        let long = secs >= 30.0 && self.has_bg(sid);
        let polls = secs >= 5.0 && (cmd.contains("tasks/task_") || cmd.contains("tasks\\task_"));
        (long || polls).then(|| ToolError::Failed(SLEEP_MSG.into()))
    }

    pub(crate) async fn shell_wait(&self, sid: &str, input: &Value, ctx: &Ctx) -> ToolResult {
        let secs = input
            .get("wait")
            .and_then(Value::as_u64)
            .ok_or_else(|| ToolError::Args("wait is a number of seconds".into()))?
            .clamp(1, WAIT_MAX);
        let end = tokio::time::Instant::now() + Duration::from_secs(secs);
        let wait_guard = self.enter_note_wait(sid);
        let wake = wait_guard.wake();
        let text = loop {
            if let Some(text) = self
                .take_notes(sid)
                .await
                .map_err(|e| ToolError::Failed(e.to_string()))?
            {
                break text;
            }
            if !self.has_bg(sid) && !self.notes_flushing(sid) {
                if let Some(text) = self
                    .take_notes(sid)
                    .await
                    .map_err(|e| ToolError::Failed(e.to_string()))?
                {
                    break text;
                }
                break "no background task is running".into();
            }
            let left = end.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() {
                break self.running_tails(sid, secs).await;
            }
            tokio::select! {
                () = ctx.cancel.cancelled() => return Err(ToolError::Cancelled),
                () = wake.notified() => {}
                () = tokio::time::sleep(POLL.min(left)) => {}
            }
        };
        drop(wait_guard);
        Ok(Output {
            text,
            ..Output::default()
        })
    }

    async fn running_tails(&self, sid: &str, secs: u64) -> String {
        let running: Vec<Task> = self
            .live_tasks()
            .values()
            .filter(|l| l.task.parent_id == sid && l.task.background && !l.task.done())
            .map(|l| l.task.clone())
            .collect();
        let mut out = format!("still running after {secs} s");
        for t in running {
            let label = match t.slug.as_deref() {
                Some(slug) if !slug.is_empty() => format!(" (@{slug})"),
                _ => String::new(),
            };
            out.push_str(&format!(
                "\ntask {}{label} \"{}\" {}",
                t.id, t.title, t.status
            ));
            if t.status == "waiting" {
                out.push_str(" (waiting for operator input)");
            } else if t.status == "pending" {
                if t.kind == "shell" {
                    out.push_str(" (queued for resources)");
                } else {
                    out.push_str(" (queued for an agent slot)");
                }
            }
            if let Some(log) = &t.log {
                let tail = tail_of(&read_log_tail(log).await);
                if !tail.is_empty() {
                    out.push('\n');
                    out.push_str(&tail);
                }
            }
        }
        out
    }

    pub(crate) async fn shell_bg(&self, sid: &str, input: Value, ctx: &Ctx) -> ToolResult {
        self.start_shell_bg(sid, input, ctx, Launch::Detached).await
    }

    pub(crate) async fn operator_shell_bg(&self, sid: &str, input: Value, ctx: &Ctx) -> ToolResult {
        if ctx.cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        self.start_shell_bg(sid, input, ctx, Launch::Handoff).await
    }

    async fn start_shell_bg(&self, sid: &str, input: Value, ctx: &Ctx, mode: Launch) -> ToolResult {
        self.require_host("background shell")
            .map_err(|e| ToolError::Failed(e.to_string()))?;
        let priority = if mode == Launch::Handoff {
            crate::Priority::Foreground
        } else {
            crate::Priority::Background
        };
        let token = CancellationToken::new();
        let mut task = self.shell_task(sid, &input);
        let path = std::path::PathBuf::from(task.log.as_deref().unwrap_or_default());
        if let Some(permit) = self
            .governor()
            .try_acquire_fresh(priority, &ctx.cancel)
            .await?
        {
            let launch = plasma_tools::shell_prepare_bg_with(
                input,
                ctx,
                &path,
                token.clone(),
                permit.shell_control(),
            )
            .await?;
            if ctx.cancel.is_cancelled() {
                drop(launch);
                drop(permit);
                let _ = tokio::fs::remove_file(&path).await;
                return Err(ToolError::Cancelled);
            }
            self.track(&task, &token);
            if let Err(e) = self.save(&task).await {
                self.live_tasks().remove(&task.id);
                self.sync_task_lock(sid);
                drop(launch);
                drop(permit);
                let _ = tokio::fs::remove_file(&path).await;
                return Err(ToolError::Failed(e.to_string()));
            }
            let bg = self.detach_shell(sid, mode, || {
                if token.is_cancelled() {
                    return Err(ToolError::Cancelled);
                }
                launch()
            });
            match bg {
                Ok(bg) => {
                    return Ok(self.watch_shell(task, async move {
                        let _permit = permit;
                        bg.await
                    }));
                }
                Err(err) => {
                    drop(permit);
                    let _ = tokio::fs::remove_file(&path).await;
                    task.log = None;
                    task.background = false;
                    if let Some(l) = self.live_tasks().get_mut(&task.id) {
                        l.task.background = false;
                    }
                    task.status = if matches!(err, ToolError::Cancelled) {
                        "cancelled"
                    } else {
                        "failed"
                    }
                    .into();
                    task.error = Some(err.to_string());
                    task.updated = now();
                    task.completed = Some(task.updated);
                    if let Err(e) = self.save(&task).await {
                        self.live_tasks().remove(&task.id);
                        self.sync_task_lock(sid);
                        return Err(ToolError::Failed(e.to_string()));
                    }
                    return Err(err);
                }
            }
        }

        let probe_launch =
            plasma_tools::shell_prepare_bg(input.clone(), ctx, &path, token.clone()).await?;
        drop(probe_launch);
        if ctx.cancel.is_cancelled() {
            let _ = tokio::fs::remove_file(&path).await;
            return Err(ToolError::Cancelled);
        }
        task.status = "pending".into();
        task.started = None;
        self.track(&task, &token);
        if let Err(e) = self.save(&task).await {
            self.live_tasks().remove(&task.id);
            self.sync_task_lock(sid);
            let _ = tokio::fs::remove_file(&path).await;
            return Err(ToolError::Failed(e.to_string()));
        }
        if let Err(err) = self.detach_shell(sid, mode, || {
            if token.is_cancelled() {
                return Err(ToolError::Cancelled);
            }
            Ok(())
        }) {
            let _ = tokio::fs::remove_file(&path).await;
            task.log = None;
            task.background = false;
            if let Some(l) = self.live_tasks().get_mut(&task.id) {
                l.task.background = false;
            }
            task.status = if matches!(err, ToolError::Cancelled) {
                "cancelled"
            } else {
                "failed"
            }
            .into();
            task.error = Some(err.to_string());
            task.updated = now();
            task.completed = Some(task.updated);
            if let Err(e) = self.save(&task).await {
                self.live_tasks().remove(&task.id);
                self.sync_task_lock(sid);
                return Err(ToolError::Failed(e.to_string()));
            }
            return Err(err);
        }
        let k = self.clone();
        let bg_ctx = Ctx {
            root: ctx.root.clone(),
            cwd: ctx.cwd.clone(),
            cancel: token.clone(),
            ask: std::sync::Arc::clone(&ctx.ask),
            out: None,
            read: None,
            confine_writes: ctx.confine_writes,
            web: std::sync::Arc::clone(&ctx.web),
        };
        let mut running_task = task.clone();
        let tid = task.id.clone();
        let queued_bg = async move {
            let permit = match k.governor().acquire(priority, &token, |_| {}).await {
                Ok(p) => p,
                Err(ToolError::Cancelled) => {
                    return plasma_tools::BgEnd {
                        error: None,
                        exit: None,
                        cancelled: true,
                        timed_out: false,
                        tail: String::new(),
                    };
                }
                Err(e) => {
                    return plasma_tools::BgEnd {
                        error: Some(e.to_string()),
                        exit: None,
                        cancelled: false,
                        timed_out: false,
                        tail: String::new(),
                    };
                }
            };
            if token.is_cancelled() {
                drop(permit);
                return plasma_tools::BgEnd {
                    error: None,
                    exit: None,
                    cancelled: true,
                    timed_out: false,
                    tail: String::new(),
                };
            }
            let started_at = now();
            running_task.status = "running".into();
            running_task.started = Some(started_at);
            running_task.updated = started_at;
            if let Some(live) = k.live_tasks().get_mut(&running_task.id) {
                live.task.status = "running".into();
                live.task.started = Some(started_at);
                live.task.updated = started_at;
            }
            let _ = k.save(&running_task).await;
            let launch = match plasma_tools::shell_prepare_bg_with(
                input,
                &bg_ctx,
                &path,
                token.clone(),
                permit.shell_control(),
            )
            .await
            {
                Ok(l) => l,
                Err(e) => {
                    return plasma_tools::BgEnd {
                        error: Some(e.to_string()),
                        exit: None,
                        cancelled: matches!(e, ToolError::Cancelled),
                        timed_out: false,
                        tail: String::new(),
                    };
                }
            };
            if token.is_cancelled() {
                return plasma_tools::BgEnd {
                    error: None,
                    exit: None,
                    cancelled: true,
                    timed_out: false,
                    tail: String::new(),
                };
            }
            match launch() {
                Ok(bg) => {
                    let _permit = permit;
                    bg.await
                }
                Err(e) => plasma_tools::BgEnd {
                    error: Some(e.to_string()),
                    exit: None,
                    cancelled: matches!(e, ToolError::Cancelled),
                    timed_out: false,
                    tail: String::new(),
                },
            }
        };
        let mut out = self.watch_shell(task, queued_bg);
        out.text = format!(
            "Queued in the background as task {tid} (waiting for resources). You will be notified when it finishes; do not poll with sleep. To wait now, call shell with wait: <seconds>."
        );
        out.metadata = json!({ "task_id": tid, "queued": true });
        Ok(out)
    }

    fn detach_shell<T>(
        &self,
        sid: &str,
        mode: Launch,
        launch: impl FnOnce() -> Result<T, ToolError>,
    ) -> Result<T, ToolError> {
        let mut runs = self.runs();
        let run = runs.get_mut(sid).ok_or(ToolError::Cancelled)?;
        if run.deleting || run.cancel.as_ref().is_none_or(|c| c.is_cancelled()) {
            return Err(ToolError::Cancelled);
        }
        let bg = launch()?;
        if mode == Launch::Handoff {
            run.cancel = None;
        }
        Ok(bg)
    }

    pub(crate) async fn shell_interactive(
        &self,
        sid: &str,
        mid: &str,
        call_id: &str,
        input: Value,
        ctx: &Ctx,
        grace: Duration,
    ) -> Result<Output, ToolError> {
        let priority = self.shell_priority(sid, false);
        let part_id = format!("tool:{call_id}");
        let mut was_queued = false;
        let permit = self
            .governor()
            .acquire(priority, &ctx.cancel, |reason| {
                was_queued = true;
                self.live(
                    sid,
                    crate::kind::PART_DELTA,
                    json!({
                        "message_id": mid,
                        "part_id": part_id,
                        "queued": true,
                        "queue_reason": reason,
                    }),
                );
            })
            .await?;
        if was_queued {
            self.live(
                sid,
                crate::kind::PART_DELTA,
                json!({
                    "message_id": mid,
                    "part_id": part_id,
                    "queued": false,
                }),
            );
        }
        let token = CancellationToken::new();
        let detach = CancellationToken::new();
        let task = self.shell_task(sid, &input);
        let log = std::path::Path::new(task.log.as_deref().unwrap_or_default());
        let mut run = match plasma_tools::shell_start_logged_with(
            input,
            ctx,
            log,
            token.clone(),
            detach.clone(),
            permit.shell_control(),
        )
        .await
        {
            Ok(run) => run,
            Err(err) => {
                drop(permit);
                let _ = tokio::fs::remove_file(log).await;
                return Err(err);
            }
        };
        tokio::select! {
            biased;
            () = ctx.cancel.cancelled() => {
                token.cancel();
                drop(run);
                drop(permit);
                let _ = tokio::fs::remove_file(log).await;
                Err(ToolError::Cancelled)
            }
            (result, _) = &mut run => {
                drop(run);
                drop(permit);
                let _ = tokio::fs::remove_file(log).await;
                result
            }
            () = tokio::time::sleep(grace) => {
                detach.cancel();
                self.finish_shell(sid, task, token, &ctx.cancel, async move {
                    let _permit = permit;
                    run.await.1
                })
                .await
            }
        }
    }

    fn shell_task(&self, sid: &str, input: &Value) -> Task {
        let cmd = input
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let tid = id("task");
        let log = self.inner.dir.join("tasks").join(format!("{tid}.log"));
        let at = now();
        Task {
            id: tid,
            parent_id: sid.to_owned(),
            session_id: String::new(),
            agent: None,
            slug: None,
            kind: "shell".into(),
            title: title(cmd),
            prompt: cmd.to_owned(),
            model: None,
            background: true,
            status: "running".into(),
            attempt: 1,
            result: None,
            error: None,
            call_id: None,
            worktree: None,
            log: Some(log.to_string_lossy().into_owned()),
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
        }
    }

    async fn finish_shell(
        &self,
        sid: &str,
        t: Task,
        token: CancellationToken,
        cancel: &CancellationToken,
        bg: impl Future<Output = plasma_tools::BgEnd> + Send + 'static,
    ) -> Result<Output, ToolError> {
        let log = std::path::PathBuf::from(t.log.as_deref().unwrap_or_default());
        if cancel.is_cancelled() {
            token.cancel();
            drop(bg);
            let _ = tokio::fs::remove_file(&log).await;
            return Err(ToolError::Cancelled);
        }
        self.track(&t, &token);
        if let Err(err) = self.detach_shell(sid, Launch::Detached, || {
            if token.is_cancelled() || cancel.is_cancelled() {
                return Err(ToolError::Cancelled);
            }
            Ok(())
        }) {
            token.cancel();
            self.live_tasks().remove(&t.id);
            self.sync_task_lock(sid);
            drop(bg);
            let _ = tokio::fs::remove_file(&log).await;
            return Err(err);
        }
        if let Err(e) = self.save(&t).await {
            token.cancel();
            self.live_tasks().remove(&t.id);
            self.sync_task_lock(sid);
            drop(bg);
            let _ = tokio::fs::remove_file(&log).await;
            return Err(ToolError::Failed(e.to_string()));
        }
        Ok(self.watch_shell(t, bg))
    }

    fn watch_shell(
        &self,
        t: Task,
        bg: impl Future<Output = plasma_tools::BgEnd> + Send + 'static,
    ) -> Output {
        let tid = t.id.clone();
        let k = self.clone();
        let mut done = t;
        let h = tokio::spawn(async move {
            let end = bg.await;
            let (status, why) = match (end.cancelled, end.timed_out, end.exit) {
                (true, _, _) => ("cancelled", Some("cancelled".to_owned())),
                (_, true, _) => ("failed", Some("timed out".to_owned())),
                (_, _, Some(0)) => ("completed", None),
                (_, _, Some(n)) => ("failed", Some(format!("exit {n}"))),
                _ => (
                    "failed",
                    Some(end.error.unwrap_or_else(|| "killed by a signal".to_owned())),
                ),
            };
            let code = end
                .exit
                .map_or_else(|| why.clone().unwrap_or_default(), |n| format!("exit {n}"));
            let path = done.log.clone().unwrap_or_default();
            let now = now();
            done.status = status.into();
            done.error = why;
            done.result = Some(format!("{code}\n{}\nfull log: {path}", end.tail));
            done.completed = Some(now);
            done.updated = now;
            if let Err(err) = k.save_and_notify(&done, |t| Some(note_of(t))).await {
                log::warn!("failed to save shell task {} end: {err}", done.id);
                k.notify(&done.parent_id, note_of(&done));
                k.live_tasks().remove(&done.id);
                k.sync_task_lock(&done.parent_id);
            }
        });
        self.track_waiter(&tid, h);
        Output {
            text: format!(
                "Running in the background as task {tid}. You will be notified when it finishes; do not poll with sleep. To wait now, call shell with wait: <seconds>."
            ),
            metadata: json!({ "task_id": tid }),
            ..Output::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, NewSession, Run};

    #[tokio::test]
    async fn deleting_a_session_cancels_a_shell_registered_at_the_handoff()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            Config::new(Vec::new(), dir.path().join("creds")),
        )?;
        let sid = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let turn = CancellationToken::new();
        k.runs().insert(
            sid.clone(),
            Run {
                cancel: Some(turn.clone()),
                ..Run::default()
            },
        );

        let task = k.shell_task(&sid, &serde_json::json!({"command": "printf harmless"}));
        let detached = CancellationToken::new();
        let register = {
            let k = k.clone();
            let sid = sid.clone();
            let detached = detached.clone();
            Box::new(move || {
                k.track(&task, &detached);
                assert!(k.detach_shell(&sid, Launch::Handoff, || Ok(())).is_ok());
            })
        };
        BEFORE_DELETE_RUN.scope(register, k.delete(&sid)).await?;
        assert!(!turn.is_cancelled(), "handoff consumes the turn token");
        assert!(
            detached.is_cancelled(),
            "deletion must cancel the task token"
        );

        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn deletion_before_shell_registration_prevents_spawn()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            Config::new(Vec::new(), dir.path().join("creds")),
        )?;
        let sid = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let turn = CancellationToken::new();
        let release = CancellationToken::new();
        let wait_for_release = release.clone();
        k.runs().insert(
            sid.clone(),
            Run {
                cancel: Some(turn.clone()),
                task: Some(tokio::spawn(async move {
                    wait_for_release.cancelled().await;
                })),
                ..Run::default()
            },
        );

        let task = k.shell_task(&sid, &serde_json::json!({"command": "printf harmless"}));
        let detached = CancellationToken::new();
        let deletion = k.delete(&sid);
        tokio::pin!(deletion);
        tokio::select! {
            biased;
            result = &mut deletion => panic!("deletion finished before the turn: {result:?}"),
            () = turn.cancelled() => {}
        }
        k.track(&task, &detached);
        assert!(!detached.is_cancelled(), "registration missed the sweep");
        let mut spawned = false;
        let result = k.detach_shell(&sid, Launch::Handoff, || {
            spawned = true;
            Ok(())
        });
        assert!(matches!(result, Err(ToolError::Cancelled)));
        assert!(!spawned, "a shell must not spawn after deletion starts");

        k.live_tasks().remove(&task.id);
        release.cancel();
        deletion.await?;
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn a_model_background_shell_does_not_spawn_after_deletion_took_the_turn_token()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            Config::new(Vec::new(), dir.path().join("creds")),
        )?;
        let sid = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let turn = CancellationToken::new();
        let release = CancellationToken::new();
        let wait_for_release = release.clone();
        k.runs().insert(
            sid.clone(),
            Run {
                cancel: Some(turn.clone()),
                task: Some(tokio::spawn(async move {
                    wait_for_release.cancelled().await;
                })),
                ..Run::default()
            },
        );
        let deletion = k.delete(&sid);
        tokio::pin!(deletion);
        tokio::select! {
            biased;
            result = &mut deletion => panic!("deletion finished before the turn: {result:?}"),
            () = turn.cancelled() => {}
        }
        let marker = dir.path().join("marker");
        let ctx = Ctx {
            root: dir.path().to_owned(),
            cwd: dir.path().to_owned(),
            cancel: CancellationToken::new(),
            ask: std::sync::Arc::new(|_| Box::pin(async { plasma_tools::Reply::Cancel })),
            out: None,
            read: None,
            confine_writes: false,
            web: std::sync::Arc::clone(&k.inner.cfg.web),
        };
        let input = serde_json::json!({
            "command": format!("touch {}", marker.display()),
            "run_in_background": true,
        });
        let res = k.shell_bg(&sid, input, &ctx).await;
        assert!(matches!(res, Err(ToolError::Cancelled)));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!marker.exists(), "a shell spawned after deletion started");
        let tasks = k.tasks(&sid).await?;
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].status, "cancelled");

        release.cancel();
        deletion.await?;
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn an_interrupt_at_the_detach_boundary_prevents_spawn()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            Config::new(Vec::new(), dir.path().join("creds")),
        )?;
        let sid = "shell-test";
        let token = CancellationToken::new();
        k.runs().insert(
            sid.into(),
            Run {
                cancel: Some(token.clone()),
                ..Run::default()
            },
        );

        let failure = k.detach_shell::<()>(sid, Launch::Handoff, || {
            Err(ToolError::Failed("spawn failed".into()))
        });
        assert!(matches!(failure, Err(ToolError::Failed(_))));
        assert!(k.interrupt(sid));
        assert!(token.is_cancelled());
        let mut spawned = false;
        let res = k.detach_shell::<()>(sid, Launch::Handoff, || {
            spawned = true;
            Ok(())
        });
        assert!(matches!(res, Err(ToolError::Cancelled)));
        assert!(!spawned, "an interrupted shell must not spawn");

        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn finish_shell_rejects_cancelled_or_inactive_parent_and_rolls_back_on_save_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            Config::new(Vec::new(), dir.path().join("creds")),
        )?;
        let sid = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;

        let task = k.shell_task(&sid, &json!({"command": "sleep 10"}));
        let log = std::path::PathBuf::from(task.log.as_deref().unwrap_or_default());
        if let Some(p) = log.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(&log, "out")?;
        let token = CancellationToken::new();
        let ctx_cancel = CancellationToken::new();
        let res = k
            .finish_shell(&sid, task.clone(), token.clone(), &ctx_cancel, async {
                plasma_tools::BgEnd {
                    error: None,
                    exit: Some(0),
                    tail: String::new(),
                    timed_out: false,
                    cancelled: true,
                }
            })
            .await;
        assert!(matches!(res, Err(ToolError::Cancelled)), "{res:?}");
        assert!(token.is_cancelled());
        assert!(!log.exists(), "log file must be removed on handoff cancel");
        assert!(k.live_tasks().is_empty());

        let turn = CancellationToken::new();
        k.runs().insert(
            sid.clone(),
            Run {
                cancel: Some(turn.clone()),
                ..Run::default()
            },
        );
        let task2 = k.shell_task(&sid, &json!({"command": "sleep 10"}));
        let log2 = std::path::PathBuf::from(task2.log.as_deref().unwrap_or_default());
        std::fs::write(&log2, "out2")?;
        let token2 = CancellationToken::new();
        k.shutdown().await;
        k.runs().insert(
            sid.clone(),
            Run {
                cancel: Some(turn),
                ..Run::default()
            },
        );
        let res = k
            .finish_shell(&sid, task2.clone(), token2.clone(), &ctx_cancel, async {
                plasma_tools::BgEnd {
                    error: None,
                    exit: Some(0),
                    tail: String::new(),
                    timed_out: false,
                    cancelled: true,
                }
            })
            .await;
        assert!(matches!(res, Err(ToolError::Failed(_))), "{res:?}");
        assert!(token2.is_cancelled());
        assert!(!log2.exists(), "log file must be removed on save rollback");
        assert!(
            !k.live_tasks().contains_key(&task2.id),
            "live_tasks must roll back when save fails"
        );
        Ok(())
    }
}
