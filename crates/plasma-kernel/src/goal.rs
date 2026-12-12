use serde_json::{Map, Value, json};

use crate::turn::Outcome;
use crate::{Job, Kernel, Result, Synthetic, ev, id, kind};

const COMPLETE: &str = "GOAL COMPLETE";
const KEY: &str = "goal";
const IDLE: u64 = 2;

type Goal = Map<String, Value>;

fn goal(meta: Option<&Value>) -> Option<&Goal> {
    let g = meta?.get(KEY)?.as_object()?;
    g.get("text")?.as_str()?;
    g.get("status")?.as_str()?;
    Some(g)
}

fn field<'a>(g: &'a Goal, k: &str) -> &'a str {
    g.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn active_goal(meta: Option<&Value>) -> Option<&str> {
    goal(meta)
        .filter(|g| field(g, "status") == "active")
        .map(|g| field(g, "text"))
}

fn start_text(g: &Goal) -> String {
    format!(
        "Session goal: {}\n\nWork toward it until it is achieved and verified. Then say so and end your reply with a line containing only {COMPLETE}.",
        field(g, "text")
    )
}

fn continue_text(g: &Goal) -> String {
    format!(
        "Continue working toward the session goal: {}. If it is achieved and verified, say so and end your reply with a line containing only {COMPLETE}.",
        field(g, "text")
    )
}

fn done(text: &str) -> bool {
    text.lines().any(|l| l.trim() == COMPLETE)
}

fn counts(g: &Goal) -> (u64, u64) {
    let n = |k| {
        g.get("loop")
            .and_then(|l| l.get(k))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    (n("n"), n("idle"))
}

fn with(meta: &Value, f: impl FnOnce(&mut Goal)) -> Value {
    let mut m = meta.clone();
    if let Some(g) = m.get_mut(KEY).and_then(Value::as_object_mut) {
        f(g);
    }
    m
}

fn why(reason: &str) -> &str {
    match reason {
        "interrupted" => "interrupted",
        "failed" => "the turn failed",
        r => r,
    }
}

impl Job {
    fn is_goal_job(&self) -> bool {
        self.synthetic
            .as_ref()
            .and_then(|s| s.metadata.as_ref())
            .is_some_and(|m| {
                m["source"] == KEY && matches!(m[KEY].as_str(), Some("start" | "continue"))
            })
    }

    pub(crate) fn drives_goal(&self) -> bool {
        self.shell.is_none() && self.compact.is_none() && !self.steer_only
    }
}

impl Kernel {
    pub(crate) async fn goal_lock(&self, sid: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = std::sync::Arc::clone(&self.runs().entry(sid.to_owned()).or_default().goal_lock);
        lock.lock_owned().await
    }

    pub async fn set_metadata(&self, sid: &str, mut meta: Value) -> Result<()> {
        let _lock = self.goal_lock(sid).await;
        let s = self.session(sid)?;
        let next = active_goal(Some(&meta));
        let changed = next != active_goal(s.metadata.as_ref());
        let starts = changed && next.is_some() && s.parent_id.is_none();
        if starts {
            self.model_for(&s).await?;
            if let Some(g) = meta.get_mut(KEY).and_then(Value::as_object_mut) {
                g.remove("loop");
                g.remove("reason");
                g.remove("reconciled");
            }
        }
        self.save_goal_metadata(sid, &meta, changed).await?;
        if starts && let Some(g) = goal(Some(&meta)) {
            let text = start_text(g);
            let desc = format!("Goal set: {}", field(g, "text"));
            self.goal_job(sid, text, desc, "start").await?;
        }
        Ok(())
    }

    async fn save_goal_metadata(&self, sid: &str, meta: &Value, changed: bool) -> Result<()> {
        let mut events = vec![ev(sid, kind::SESSION_UPDATED, json!({ "metadata": meta }))];
        if changed && let Some(r) = self.runs().get(sid) {
            events.extend(r.queue.iter().filter(|j| j.is_goal_job()).filter_map(|j| {
                let rid = j.request_id.as_ref()?;
                Some(ev(
                    sid,
                    kind::PROMPT_CANCELLED,
                    json!({ "request_id": rid }),
                ))
            }));
        }
        self.append(events).await?;
        if changed && let Some(r) = self.runs().get_mut(sid) {
            r.goal_generation += 1;
            r.queue.retain(|j| !j.is_goal_job());
        }
        Ok(())
    }

    async fn goal_job(&self, sid: &str, text: String, desc: String, mark: &str) -> Result<()> {
        let rid = id("inbox");
        let syn = Synthetic {
            description: Some(desc),
            metadata: Some(json!({ KEY: mark, "source": KEY })),
        };
        let job = Job {
            synthetic: Some(syn),
            ..Job::default()
        };
        self.enqueue(sid, &rid, &text, job, false).await.map(|_| ())
    }

    async fn goal_note(&self, sid: &str, text: &str) -> Result<()> {
        let meta = json!({ KEY: "end", "source": KEY });
        self.append(crate::notify::note_events(sid, text, text, &meta))
            .await?;
        Ok(())
    }

    async fn goal_write(&self, sid: &str, meta: &Value, f: impl FnOnce(&mut Goal)) -> Result<()> {
        let next = with(meta, f);
        self.save_goal_metadata(
            sid,
            &next,
            active_goal(Some(meta)) != active_goal(Some(&next)),
        )
        .await
    }

    async fn goal_pause(&self, sid: &str, meta: &Value, reason: &str) -> Result<()> {
        let r = reason.to_owned();
        self.goal_write(sid, meta, move |g| {
            g.insert("status".into(), json!("paused"));
            g.insert("reason".into(), json!(r));
        })
        .await?;
        self.goal_note(sid, &format!("Goal paused: {reason}")).await
    }

    pub(crate) async fn goal_step(&self, sid: &str, generation: u64, out: &Outcome) -> Result<()> {
        let _lock = self.goal_lock(sid).await;
        if self
            .runs()
            .get(sid)
            .is_none_or(|r| r.goal_generation != generation)
        {
            return Ok(());
        }
        let s = self.session(sid)?;
        if s.parent_id.is_some() {
            return Ok(());
        }
        let Some(meta) = s.metadata.as_ref() else {
            return Ok(());
        };
        let Some(g) = goal(Some(meta)) else {
            return Ok(());
        };
        if field(g, "status") != "active" {
            return Ok(());
        }
        if !matches!(out.reason, "stop" | "length") {
            return self.goal_pause(sid, meta, why(out.reason)).await;
        }
        if done(&out.text) {
            let open = {
                let reader = self.reader().await?;
                crate::todo::open_steps(&crate::todo::items(
                    &reader.aggregate_of(sid, &[kind::TODO_UPDATED])?,
                ))
            };
            if !open.is_empty() {
                if g.get("reconciled").and_then(Value::as_bool) == Some(true) {
                    return self
                        .goal_pause(
                            sid,
                            meta,
                            &format!("todo steps still open, needs review: {}", open.join("; ")),
                        )
                        .await;
                }
                self.goal_write(sid, meta, |g| {
                    g.insert("reconciled".into(), json!(true));
                })
                .await?;
                let text = format!(
                    "The goal is not complete yet: these todo steps are still open: {}. Mark each one done, skipped or failed with the todo tool (or finish them), then end your reply with a line containing only {COMPLETE}.",
                    open.join("; ")
                );
                return self
                    .goal_job(
                        sid,
                        text,
                        "Goal: closing open todo steps".into(),
                        "continue",
                    )
                    .await;
            }
            self.goal_write(sid, meta, |g| {
                g.insert("status".into(), json!("completed"));
            })
            .await?;
            return self.goal_note(sid, "Goal completed").await;
        }
        let (n, idle) = counts(g);
        let idle = match (out.calls, out.cont) {
            (0, true) => idle + 1,
            (0, false) => idle,
            _ => 0,
        };
        if idle >= IDLE {
            return self
                .goal_pause(sid, meta, "two continuations made no tool calls")
                .await;
        }
        let queued = self
            .runs()
            .get(sid)
            .is_some_and(|r| r.queue.iter().any(Job::drives_goal));
        let n = if queued { n } else { n + 1 };
        let text = continue_text(g);
        self.goal_write(sid, meta, move |g| {
            g.insert("loop".into(), json!({ "n": n, "idle": idle }));
        })
        .await?;
        if queued {
            return Ok(());
        }
        self.goal_job(sid, text, format!("Goal: continuing ({n})"), "continue")
            .await
    }
}
