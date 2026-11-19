use std::future::Future;

use plasma_tools::{Ctx, Error as ToolError, Output};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::notify::note_of;
use crate::task::{FOREGROUND_GRACE, Task};
use crate::{Kernel, id, now};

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
        let tid = t.id.clone();
        let k = self.clone();
        let mut done = t.clone();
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
        Ok(Output {
            text: format!("started task {tid}; you will be notified when it exits"),
            ..Output::default()
        })
    }
}
