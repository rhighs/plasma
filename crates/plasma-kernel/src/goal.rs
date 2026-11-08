use serde_json::{Map, Value, json};

use crate::turn::Outcome;
use crate::{Job, Kernel, Result, Synthetic, ev, id, kind};

const COMPLETE: &str = "GOAL COMPLETE";
const KEY: &str = "goal";
const CAP: u64 = 25;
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

fn pending(g: &Goal) -> Vec<&str> {
    g.get("acceptance")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|c| {
            g.get("evidence")
                .and_then(|e| e.get(*c)?.get("status")?.as_str())
                != Some("met")
        })
        .collect()
}

fn start_text(g: &Goal) -> String {
    let mut out = format!("Session goal: {}", field(g, "text"));
    let todo = pending(g);
    if !todo.is_empty() {
        out.push_str("\n\nAcceptance criteria:");
        for c in todo {
            out.push_str("\n- ");
            out.push_str(c);
        }
    }
    out.push_str(&format!(
        "\n\nWork toward it until it is achieved and verified. Then say so and end your reply with a line containing only {COMPLETE}."
    ));
    out
}

fn continue_text(g: &Goal) -> String {
    let todo = pending(g);
    let left = if todo.is_empty() {
        String::new()
    } else {
        format!(
            " Acceptance criteria still without met evidence: {}.",
            todo.join("; ")
        )
    };
    format!(
        "Continue working toward the session goal: {}.{left} If it is achieved and verified, say so and end your reply with a line containing only {COMPLETE}.",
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
        "denied" => "a hook denied the prompt",
        "length" => "the output limit was reached",
        "max_steps" => "the step limit was reached",
        r => r,
    }
}

impl Kernel {
    /// Replaces a session's metadata. A goal that becomes active, or changes
    /// its text while active, starts work toward it.
    pub async fn set_metadata(&self, sid: &str, mut meta: Value) -> Result<()> {
        let s = self.session(sid)?;
        let before = goal(s.metadata.as_ref());
        let starts = s.parent_id.is_none()
            && goal(Some(&meta)).is_some_and(|g| {
                field(g, "status") == "active"
                    && before.is_none_or(|b| {
                        field(b, "status") != "active" || field(b, "text") != field(g, "text")
                    })
            });
        if starts && let Some(g) = meta.get_mut(KEY).and_then(Value::as_object_mut) {
            g.remove("loop");
            g.remove("reason");
        }
        self.append(vec![ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "metadata": meta }),
        )])
        .await?;
        if starts && let Some(g) = goal(Some(&meta)) {
            let text = start_text(g);
            let desc = format!("Goal set: {}", field(g, "text"));
            self.goal_job(sid, text, desc, "start").await?;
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

    /// A line in the transcript that no turn follows.
    async fn goal_note(&self, sid: &str, text: &str) -> Result<()> {
        let (rid, mid) = (id("inbox"), id("msg"));
        let meta = json!({ KEY: "end", "source": KEY });
        self.append(vec![
            ev(
                sid,
                kind::PROMPT_QUEUED,
                json!({ "request_id": rid, "text": text, "synthetic": true, "description": text, "metadata": meta }),
            ),
            ev(
                sid,
                kind::MESSAGE_CREATED,
                json!({ "id": mid, "role": "user", "request_id": rid, "synthetic": true, "description": text, "metadata": meta }),
            ),
            crate::turn::part(sid, &mid, "text", "text", json!({ "text": text, "synthetic": true })),
        ])
        .await?;
        Ok(())
    }

    async fn goal_write(&self, sid: &str, meta: &Value, f: impl FnOnce(&mut Goal)) -> Result<()> {
        let next = with(meta, f);
        self.append(vec![ev(
            sid,
            kind::SESSION_UPDATED,
            json!({ "metadata": next }),
        )])
        .await?;
        Ok(())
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

    /// Runs after each model turn: ends the goal on the completion line,
    /// otherwise asks for one more turn, within the caps.
    pub(crate) async fn goal_step(&self, sid: &str, out: &Outcome) -> Result<()> {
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
        if out.reason != "stop" {
            return self.goal_pause(sid, meta, why(out.reason)).await;
        }
        if done(&out.text) {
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
        if n >= CAP {
            return self
                .goal_pause(sid, meta, &format!("{CAP} continuations used"))
                .await;
        }
        let queued = self.runs().get(sid).is_some_and(|r| !r.queue.is_empty());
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
