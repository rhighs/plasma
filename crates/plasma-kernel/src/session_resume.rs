use std::collections::HashSet;

use plasma_provider::Tool;
use plasma_tools::{Ctx, Output};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::task::{self, Task, reason};
use crate::turn::unrecorded;
use crate::{Admission, Error, Kernel, Result, Signal, id, kind, now};

pub(crate) const NAME: &str = "session_resume";

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.into(),
        description: "Preview existing sessions by ID, or attach and resume them here. Omit prompt to preview; show the matched sessions before resuming a broad selection. Already running sessions are followed, not prompted again.".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "session_ids": {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 32},
                "prompt": {"type": "string"}
            },
            "required": ["session_ids"]
        }),
    }
}

impl Kernel {
    pub(crate) async fn session_resume_tool(
        &self,
        parent: &str,
        call: &str,
        input: &Value,
        ctx: &Ctx,
    ) -> std::result::Result<Output, plasma_tools::Error> {
        use plasma_tools::Error::{Args, Failed};
        let fail = |e: Error| Failed(e.to_string());
        let ids = input
            .get("session_ids")
            .and_then(Value::as_array)
            .filter(|ids| (1..=32).contains(&ids.len()))
            .ok_or_else(|| Args("provide 1–32 session IDs".into()))?;
        let mut children = Vec::new();
        let mut seen = HashSet::new();
        for value in ids {
            let sid = value
                .as_str()
                .ok_or_else(|| Args("expected a session ID".into()))?;
            if seen.insert(sid) {
                children.push(self.session(sid).map_err(fail)?);
            }
        }
        let Some(prompt) = input.get("prompt") else {
            let matches: Vec<_> = children
                .iter()
                .map(|s| {
                    json!({
                        "id": s.id, "title": s.title, "status": s.status, "directory": s.directory
                    })
                })
                .collect();
            return Ok(Output {
                text: json!(matches).to_string(),
                ..Output::default()
            });
        };
        let prompt = prompt
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Args("prompt must be a nonempty string".into()))?;
        for child in &children {
            plasma_tools::permit(ctx, NAME, &child.id).await?;
        }
        let _guard = self.inner.resume.lock().await;
        // Include original ancestry as well as attached edges in the cycle check.
        let mut ancestors = vec![parent.to_owned()];
        let mut visited = HashSet::new();
        let edges: Vec<_> = self
            .query(|r| {
                let mut edges = Vec::new();
                for p in r.aggregates_with(kind::TASK_UPDATED)? {
                    edges.extend(
                        task::fold(&r.aggregate_of(&p, &[kind::TASK_UPDATED])?)
                            .into_iter()
                            .filter(|t| t.kind == "resumed" && !t.done()),
                    );
                }
                Ok(edges)
            })
            .await
            .map_err(fail)?;
        while let Some(sid) = ancestors.pop() {
            if !visited.insert(sid.clone()) {
                continue;
            }
            if let Ok(s) = self.session(&sid) {
                ancestors.extend(s.parent_id);
            }
            ancestors.extend(
                edges
                    .iter()
                    .filter(|t| t.session_id == sid)
                    .map(|t| t.parent_id.clone()),
            );
        }
        if children.iter().any(|s| visited.contains(&s.id)) {
            return Err(Args(
                "cannot attach this session or one of its ancestors".into(),
            ));
        }
        let mut attached = Vec::new();
        for child in children {
            let existing = edges.iter().find(|t| t.session_id == child.id);
            if let Some(t) = existing {
                if t.parent_id != parent {
                    attached.push(json!({"id": child.id, "status": "blocked", "reason": "already attached to another session"}));
                    continue;
                }
                attached.push(json!({"id": child.id, "task": t.id, "status": t.status}));
                continue;
            }
            let slug = match child.slug {
                Some(slug) => slug,
                None => {
                    let name = child.agent.as_deref().filter(|name| *name != "build");
                    let slug = crate::agent::slug(name.unwrap_or(&child.title), &child.id);
                    self.append(vec![crate::ev(
                        &child.id,
                        kind::SESSION_UPDATED,
                        json!({"slug": slug}),
                    )])
                    .await
                    .map_err(fail)?;
                    slug
                }
            };
            let time = now();
            let t = Task {
                id: id("task"),
                parent_id: parent.into(),
                session_id: child.id,
                agent: child.agent.unwrap_or_else(|| "build".into()),
                kind: "resumed".into(),
                slug: Some(slug),
                title: child.title,
                prompt: prompt.into(),
                model: child.model,
                background: true,
                status: "pending".into(),
                attempt: 1,
                result: None,
                error: None,
                log: None,
                call_id: Some(call.into()),
                workflow: false,
                created: time,
                updated: time,
                started: None,
                completed: None,
            };
            let token = CancellationToken::new();
            self.save(&t).await.map_err(fail)?;
            self.track(&t, &token);
            attached.push(json!({"id": t.session_id, "task": t.id, "status": t.status}));
            let k = self.clone();
            let task_id = t.id.clone();
            let handle = tokio::spawn(async move { k.drive_resumed(t, token).await });
            if let Some(live) = self.live_tasks().get_mut(&task_id) {
                live.bg = Some(handle);
            }
        }
        Ok(Output {
            text: json!(attached).to_string(),
            ..Output::default()
        })
    }

    async fn drive_resumed(&self, mut t: Task, token: CancellationToken) {
        let res = self.follow_resumed(&mut t, &token).await;
        let (status, error) = match res {
            Ok((status, error)) => (status, error),
            Err(e) => ("failed", Some(e.to_string())),
        };
        t.status = status.into();
        t.error = error;
        let time = now();
        t.updated = time.max(t.updated.saturating_add(1));
        t.completed = Some(time);
        if let Err(e) = self.save(&t).await {
            log::warn!("could not settle resumed task {}: {e}", t.id);
        }
    }

    async fn follow_resumed(
        &self,
        t: &mut Task,
        token: &CancellationToken,
    ) -> Result<(&'static str, Option<String>)> {
        let child = t.session_id.clone();
        let mut rx = self.subscribe();
        let rid = format!("resume:{}", t.id);
        let mut turn = self.active_resume_turn(&child)?;
        if turn.is_none() {
            let admission = self
                .prompt_files(&child, &rid, &t.prompt, Vec::new(), false)
                .await?;
            if let Admission::Queued(_) = admission {
                t.status = "blocked".into();
                t.error = Some("waiting for the session's current work".into());
                t.updated = now().max(t.updated.saturating_add(1));
                self.save(t).await?;
            }
        }
        loop {
            let receipt = if turn.is_none() {
                let (c, id) = (child.clone(), rid.clone());
                self.query(move |r| Ok(r.input(&c, &id)?.val)).await?
            } else {
                None
            };
            if let Some(receipt) = receipt {
                turn = receipt["turnID"].as_str().map(str::to_owned);
                if turn.is_none()
                    && matches!(receipt["state"].as_str(), Some("rejected" | "cancelled"))
                {
                    return Ok(("cancelled", Some("Resume prompt was not delivered".into())));
                }
            }
            if let Some(turn) = &turn {
                let c = child.clone();
                let events = self
                    .query(move |r| Ok(r.aggregate_of(&c, &[kind::TURN_FINISHED])?))
                    .await?;
                if let Some(e) = events.iter().find(|e| e.data["turn_id"] == *turn) {
                    return Ok(match reason(e).as_str() {
                        "stop" => ("completed", None),
                        "interrupted" => (
                            "cancelled",
                            e.data["by"]
                                .as_str()
                                .map(|by| format!("Interrupted by {by}")),
                        ),
                        other => (
                            "failed",
                            Some(
                                e.data["error"]
                                    .as_str()
                                    .or_else(|| e.data["message"].as_str())
                                    .unwrap_or(other)
                                    .into(),
                            ),
                        ),
                    });
                }
                if t.started.is_none() {
                    t.status = "running".into();
                    let time = now();
                    t.started = Some(time);
                    t.updated = time.max(t.updated.saturating_add(1));
                    t.error = None;
                    self.save(t).await?;
                }
            }
            loop {
                let signal = tokio::select! {
                    () = token.cancelled() => return Ok(("cancelled", Some("Stopped following the session".into()))),
                    signal = rx.recv() => signal,
                };
                if let Ok(sig) = &signal
                    && let Some(msg) = unrecorded(sig, &child, turn.as_deref(), Some(&rid))
                {
                    return Ok(("failed", Some(msg)));
                }
                match signal {
                    Ok(Signal::Durable(e)) if e.aggregate_id == child => break,
                    Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return Err(Error::Stopped),
                    _ => {}
                }
            }
        }
    }

    fn active_resume_turn(&self, child: &str) -> Result<Option<String>> {
        let evs =
            self.read(|r| Ok(r.aggregate_of(child, &[kind::TURN_STARTED, kind::TURN_FINISHED])?))?;
        Ok(evs
            .last()
            .filter(|e| e.kind == kind::TURN_STARTED)
            .and_then(|e| e.data["turn_id"].as_str().map(str::to_owned)))
    }
}
