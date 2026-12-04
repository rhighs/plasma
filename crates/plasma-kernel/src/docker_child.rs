mod runner;

use plasma_tools::{Error as ToolError, Output};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::{Kernel, NewSession, id};

pub(crate) use runner::recover;

type ToolResult = Result<Output, ToolError>;

fn failed(e: impl std::fmt::Display) -> ToolError {
    ToolError::Failed(e.to_string())
}

impl Kernel {
    pub(crate) async fn docker_child(
        &self,
        parent: &str,
        description: &str,
        prompt: &str,
        model: Option<String>,
        cancel: &CancellationToken,
    ) -> ToolResult {
        self.require_host("Docker delegation").map_err(failed)?;
        let session = self.session(parent).map_err(failed)?;
        if session.parent_id.is_some() {
            return Err(ToolError::Denied(
                "subagents cannot start a Docker worker".into(),
            ));
        }
        let token = cancel.child_token();
        let _guard = token.clone().drop_guard();
        let permit = tokio::select! {
            biased;
            () = token.cancelled() => return Err(ToolError::Cancelled),
            permit = std::sync::Arc::clone(&self.inner.slots).acquire_owned() => permit.map_err(failed)?,
        };
        let mut cfg = self.inner.cfg.clone();
        cfg.docker_child = true;
        cfg.providers = self.providers();
        cfg.resources = self.resource_config();
        cfg.discovery_dir = Some(self.discovery_dir());
        cfg.model = model.or(self.selected_for(&session).map_err(failed)?);
        cfg.recover = false;
        let container_limits = cfg.resources.sandbox_container_limits();
        let parent_dir = self.inner.dir.clone();
        let title = description.to_owned();
        let prompt = prompt.to_owned();
        self.inner
            .docker_jobs
            .spawn(async move {
                let _permit = permit;
                let image = cfg.docker_child_image.take();
                let worker = tokio::task::spawn_blocking(move || {
                    runner::Worker::create(&parent_dir, image.as_deref(), container_limits)
                })
                .await
                .map_err(failed)?
                .map_err(failed)?;
                let store = worker.store.clone();
                let runner = worker.runner.clone();
                let result = async {
                    if token.is_cancelled() {
                        return Err(ToolError::Cancelled);
                    }
                    let root = store.clone();
                    let child = tokio::task::spawn_blocking(move || {
                        Kernel::open_sandbox(&root, cfg, runner)
                    })
                    .await
                    .map_err(failed)?
                    .map_err(failed)?;
                    let result = child.docker_worker_turn(title, &prompt, &token).await;
                    child.shutdown().await;
                    result
                }
                .await;
                let cleanup = tokio::task::spawn_blocking(move || worker.cleanup()).await;
                if let Err(e) = cleanup.map_err(failed).and_then(|r| r.map_err(failed)) {
                    let prior = result
                        .err()
                        .map_or_else(String::new, |err| format!("{err}; "));
                    return Err(failed(format!(
                        "{prior}Docker worker cleanup failed (store {}): {e}",
                        store.display()
                    )));
                }
                result
            })
            .await
            .map_err(failed)?
    }

    async fn docker_worker_turn(
        &self,
        title: String,
        prompt: &str,
        token: &CancellationToken,
    ) -> ToolResult {
        let directory = self
            .sandbox_directory()
            .ok_or_else(|| failed("missing Docker workspace"))?;
        let sid = self
            .create(NewSession {
                title,
                directory: directory.display().to_string(),
                ..NewSession::default()
            })
            .await
            .map_err(failed)?;
        let store = &self.inner.dir;
        let failure = |e| {
            failed(format!(
                "Docker worker {sid} (store {}): {e}",
                store.display()
            ))
        };
        let rid = id("req");
        let end = self.inner.ends.wait(&sid, Some(&rid));
        if token.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        tokio::select! {
            biased;
            () = token.cancelled() => return Err(ToolError::Cancelled),
            admission = self.prompt(&sid, &rid, prompt) => admission.map_err(failure)?,
        };
        let reason = self
            .wait_turn(&sid, Some(&rid), end, token)
            .await
            .map_err(failure)?;
        match reason.as_str() {
            "interrupted" => Err(ToolError::Cancelled),
            "failed" | "denied" => Err(failure(crate::Error::Agent(
                self.last_error(&sid).await.map_err(failure)?,
            ))),
            _ => Ok(Output {
                text: self.final_text(&sid).await.map_err(failure)?,
                metadata: json!({"isolation":"docker", "status":"completed", "session_id":sid, "store":store}),
                ..Output::default()
            }),
        }
    }
}
