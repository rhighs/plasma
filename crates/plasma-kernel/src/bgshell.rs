use std::future::Future;

use plasma_tools::{Ctx, Error as ToolError, Output};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::notify::note_of;
use crate::task::{FOREGROUND_GRACE, Task};
use crate::{Kernel, id, now};

type ToolResult = Result<Output, ToolError>;

#[cfg(test)]
tokio::task_local! {
    pub(crate) static BEFORE_DELETE_RUN: Box<dyn Fn() + Send + Sync>;
}

const SLEEP_MSG: &str = "not run: a background task is running and you will be notified when it ends. Do not sleep; end your turn or use run_in_background.";

fn title(cmd: &str) -> String {
    let line = cmd.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(60) {
        Some((i, _)) => format!("{}…", &line[..i]),
        None => line.to_owned(),
    }
}

impl Kernel {
    pub(crate) fn shell_guard(&self, sid: &str, input: &Value) -> Option<ToolError> {
        let cmd = input.get("command")?.as_str()?;
        (plasma_tools::is_long_sleep(cmd) && self.has_bg(sid))
            .then(|| ToolError::Failed(SLEEP_MSG.into()))
    }

    pub(crate) async fn shell_bg(
        &self,
        sid: &str,
        input: Value,
        ctx: &Ctx,
    ) -> Result<Output, ToolError> {
        let token = CancellationToken::new();
        let task = self.shell_task(sid, &input);
        let log = std::path::Path::new(task.log.as_deref().unwrap_or_default());
        let bg = plasma_tools::shell_start_bg(input, ctx, log, token.clone()).await?;
        self.finish_shell(task, token, bg).await
    }

    pub(crate) async fn operator_shell_bg(&self, sid: &str, input: Value, ctx: &Ctx) -> ToolResult {
        if ctx.cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        if !self.can_detach(sid) {
            return Err(ToolError::Denied(
                "This session cannot detach a shell command".into(),
            ));
        }
        let token = CancellationToken::new();
        let mut task = self.shell_task(sid, &input);
        let path = std::path::PathBuf::from(task.log.as_deref().unwrap_or_default());
        let launch = plasma_tools::shell_prepare_bg(input, ctx, &path, token.clone()).await?;
        if ctx.cancel.is_cancelled() {
            drop(launch);
            let _ = tokio::fs::remove_file(&path).await;
            return Err(ToolError::Cancelled);
        }
        self.track(&task, &token);
        if let Err(e) = self.save(&task).await {
            self.live_tasks().remove(&task.id);
            drop(launch);
            let _ = tokio::fs::remove_file(&path).await;
            return Err(ToolError::Failed(e.to_string()));
        }
        let bg = self.detach_shell(sid, || {
            if token.is_cancelled() {
                return Err(ToolError::Cancelled);
            }
            launch()
        });
        match bg {
            Ok(bg) => Ok(self.watch_shell(task, bg)),
            Err(err) => {
                let _ = tokio::fs::remove_file(&path).await;
                task.log = None;
                task.status = if matches!(err, ToolError::Cancelled) {
                    "cancelled"
                } else {
                    "failed"
                }
                .into();
                task.error = Some(err.to_string());
                task.updated = now();
                task.completed = Some(task.updated);
                self.save(&task)
                    .await
                    .map_err(|e| ToolError::Failed(e.to_string()))?;
                Err(err)
            }
        }
    }

    fn detach_shell<T>(
        &self,
        sid: &str,
        launch: impl FnOnce() -> Result<T, ToolError>,
    ) -> Result<T, ToolError> {
        // Interrupt takes this same lock to remove the turn token.
        let mut runs = self.runs();
        let run = runs.get_mut(sid).ok_or(ToolError::Cancelled)?;
        if run.cancel.as_ref().is_none_or(|c| c.is_cancelled()) {
            return Err(ToolError::Cancelled);
        }
        let bg = launch()?;
        run.cancel = None;
        Ok(bg)
    }

    pub(crate) async fn shell_interactive(
        &self,
        sid: &str,
        input: Value,
        ctx: &Ctx,
    ) -> Result<Output, ToolError> {
        let token = CancellationToken::new();
        let task = self.shell_task(sid, &input);
        let log = std::path::Path::new(task.log.as_deref().unwrap_or_default());
        let mut run = plasma_tools::shell_start_logged(input, ctx, log, token.clone()).await?;
        tokio::select! {
            biased;
            () = ctx.cancel.cancelled() => {
                drop(run);
                let _ = tokio::fs::remove_file(log).await;
                Err(ToolError::Cancelled)
            }
            (result, _) = &mut run => {
                drop(run);
                let _ = tokio::fs::remove_file(log).await;
                result
            }
            () = tokio::time::sleep(FOREGROUND_GRACE) => {
                self.finish_shell(task, token, async move { run.await.1 }).await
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
            agent: "shell".into(),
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
            workflow: false,
            log: Some(log.to_string_lossy().into_owned()),
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
        }
    }

    async fn finish_shell(
        &self,
        t: Task,
        token: CancellationToken,
        bg: impl Future<Output = plasma_tools::BgEnd> + Send + 'static,
    ) -> Result<Output, ToolError> {
        self.track(&t, &token);
        self.save(&t)
            .await
            .map_err(|e| ToolError::Failed(e.to_string()))?;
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
                _ => ("failed", Some("killed by a signal".to_owned())),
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
            if k.save(&done).await.is_ok() {
                k.notify(&done.parent_id, note_of(&done));
            }
        });
        self.track_waiter(&tid, h);
        Output {
            text: format!("started task {tid}; you will be notified when it exits"),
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
                assert!(k.detach_shell(&sid, || Ok(())).is_ok());
            })
        };
        // Complete registration and handoff at the point where deletion used to
        // have already swept live tasks, without relying on thread scheduling.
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
        // Poll deletion through its task sweep, but hold the turn open so
        // detach must reject the existing run with its turn token removed.
        tokio::select! {
            biased;
            result = &mut deletion => panic!("deletion finished before the turn: {result:?}"),
            () = turn.cancelled() => {}
        }
        k.track(&task, &detached);
        assert!(!detached.is_cancelled(), "registration missed the sweep");
        let mut spawned = false;
        let result = k.detach_shell(&sid, || {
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

        // A failed launch must not consume the turn's ability to interrupt.
        let failure = k.detach_shell::<()>(sid, || Err(ToolError::Failed("spawn failed".into())));
        assert!(matches!(failure, Err(ToolError::Failed(_))));
        assert!(k.interrupt(sid));
        assert!(token.is_cancelled());
        let mut spawned = false;
        let res = k.detach_shell::<()>(sid, || {
            spawned = true;
            Ok(())
        });
        assert!(matches!(res, Err(ToolError::Cancelled)));
        assert!(!spawned, "an interrupted shell must not spawn");

        k.shutdown().await;
        Ok(())
    }
}
