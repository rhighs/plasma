use plasma_store::{Event, NewEvent, Reader};
use plasma_tools::Reply;
use serde_json::{Value, json};

use crate::{Error, Kernel, Result, kind};

pub(crate) const MAX_POSTED: usize = 16;
const MAX_ANSWER: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Open,
    Answered,
    Cancelled,
    Expired,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Answered => "answered",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Question {
    pub id: String,
    pub session_id: String,
    pub turn_id: Option<String>,
    pub blocking: bool,
    pub questions: Value,
    pub asked: i64,
    pub(crate) seq: i64,
    pub status: Status,
    pub closed: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Asked {
    pub question: Question,
    pub title: String,
    pub agent: Option<String>,
    pub parent_id: Option<String>,
}

impl Asked {
    fn listed(&self) -> bool {
        self.question.status == Status::Open
    }
}

pub(crate) fn fold(sid: &str, evs: &[Event]) -> Vec<Question> {
    let mut out: Vec<Question> = Vec::new();
    for e in evs {
        match e.kind.as_str() {
            kind::REQUEST_OPENED if e.data.get("type") == Some(&json!("question")) => {
                let Some(id) = e.data.get("request_id").and_then(Value::as_str) else {
                    continue;
                };
                out.push(Question {
                    id: id.to_owned(),
                    session_id: sid.to_owned(),
                    turn_id: e
                        .data
                        .get("turn_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    blocking: e.data.get("blocking").and_then(Value::as_bool) != Some(false),
                    questions: e.data.get("questions").cloned().unwrap_or(Value::Null),
                    asked: e.created,
                    seq: e.stream_seq,
                    status: Status::Open,
                    closed: None,
                });
            }
            kind::REQUEST_DEFERRED => {
                if let Some(q) = out.iter_mut().find(|q| e.data["request_id"] == q.id) {
                    q.blocking = false;
                }
            }
            kind::REQUEST_RESOLVED => {
                let rid = e.data.get("request_id").and_then(Value::as_str);
                let Some(q) = out
                    .iter_mut()
                    .find(|q| Some(q.id.as_str()) == rid && q.status == Status::Open)
                else {
                    continue;
                };
                if e.data["reason"] == "expired" {
                    q.blocking = false;
                    continue;
                }
                q.status = match e.data.pointer("/reply/type").and_then(Value::as_str) {
                    Some("answer") => Status::Answered,
                    _ => Status::Cancelled,
                };
                q.closed = Some(e.created);
            }
            kind::TURN_FINISHED => {
                for q in out
                    .iter_mut()
                    .filter(|q| q.status == Status::Open && q.blocking)
                {
                    q.blocking = false;
                }
            }
            _ => {}
        }
    }
    out
}

const KINDS: [&str; 4] = [
    kind::REQUEST_OPENED,
    kind::REQUEST_DEFERRED,
    kind::REQUEST_RESOLVED,
    kind::TURN_FINISHED,
];

fn load(r: &Reader, sid: &str) -> Result<Vec<Asked>> {
    let Some(s) = r.session(sid)?.val else {
        return Ok(Vec::new());
    };
    let mut qs = fold(sid, &r.aggregate_of(sid, &KINDS)?);
    if let Some(parent) = &s.parent_id {
        for q in &mut qs {
            if q.status == Status::Open
                && r.has_in(parent, &format!("prompt:{parent}:answer:{}", q.id))?
            {
                q.status = Status::Answered;
            }
        }
    }
    Ok(qs
        .into_iter()
        .map(|question| Asked {
            question,
            title: s.title.clone(),
            agent: s.agent.clone(),
            parent_id: s.parent_id.clone(),
        })
        .collect())
}

fn closed_message(q: &Question) -> &'static str {
    match q.status {
        Status::Answered => "the question was already answered",
        Status::Cancelled => "the question was dismissed",
        Status::Expired if q.blocking => "the question expired: the turn that asked it has ended",
        Status::Expired => "the question is stale: the agent that asked it has finished",
        Status::Open => "the question is not open",
    }
}

pub fn validate(questions: &Value, answer: &Value) -> std::result::Result<Value, String> {
    let mut out = serde_json::Map::new();
    let fields = questions.as_array().ok_or("invalid question fields")?;
    let mut labels = std::collections::HashSet::new();
    let indexed = fields.iter().any(|q| {
        let label = q["question"].as_str().unwrap_or("");
        label.is_empty() || !labels.insert(label)
    });
    for (i, q) in fields.iter().enumerate() {
        let n = i + 1;
        let text = q.get("question").and_then(Value::as_str).unwrap_or("");
        let options: Vec<&str> = q
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let multiple = q.get("multiple").and_then(Value::as_bool) == Some(true);
        let val = answer
            .get(format!("q{i}"))
            .ok_or_else(|| format!("question {n} needs an answer"))?;
        let checked = if multiple {
            let picks: Vec<&str> = val
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if picks.is_empty() || val.as_array().map_or(0, Vec::len) != picks.len() {
                return Err(format!("question {n} needs a list of options"));
            }
            if let Some(bad) = picks.iter().find(|p| !options.contains(p)) {
                return Err(format!("question {n}: {bad:?} is not an option"));
            }
            json!(picks)
        } else {
            let s = val
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("question {n} needs a text answer"))?;
            if s.chars().count() > MAX_ANSWER {
                return Err(format!("question {n} answer is too long"));
            }
            json!(s)
        };
        let key = if indexed {
            format!("q{i}")
        } else {
            text.to_owned()
        };
        out.insert(key, checked);
    }
    Ok(Value::Object(out))
}

fn note(id: &str, fields: &Value, answers: &Value) -> (String, String) {
    let mut text = String::new();
    let mut first = String::new();
    for (i, field) in fields.as_array().into_iter().flatten().enumerate() {
        let q = field["question"].as_str().unwrap_or("");
        let a = &answers[format!("q{i}")];
        let a = match a {
            Value::Array(v) => v
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            v => v.as_str().unwrap_or_default().to_owned(),
        };
        if first.is_empty() {
            first = q.chars().take(80).collect();
        }
        text.push_str(&format!("Q: {q}\nA: {a}\n"));
    }
    (
        format!("<question-answer id=\"{id}\">\n{text}</question-answer>"),
        format!("answered: {first}"),
    )
}

impl Kernel {
    pub async fn questions(&self) -> Result<Vec<Asked>> {
        self.query(|r| {
            let mut sids: Vec<String> = Vec::new();
            for e in r.events_where(kind::REQUEST_OPENED, "$.type", "question")? {
                if !sids.contains(&e.aggregate_id) {
                    sids.push(e.aggregate_id);
                }
            }
            let mut out = Vec::new();
            for sid in sids {
                out.extend(load(r, &sid)?.into_iter().filter(Asked::listed));
            }
            out.sort_by_key(|a| a.question.asked);
            Ok(out)
        })
        .await
    }

    pub async fn questions_for(&self, sid: &str) -> Result<Vec<Asked>> {
        let sid = sid.to_owned();
        self.query(move |r| {
            let mut out: Vec<Asked> = load(r, &sid)?
                .into_iter()
                .filter(|a| a.question.status == Status::Open)
                .collect();
            out.sort_by_key(|a| a.question.asked);
            Ok(out)
        })
        .await
    }

    pub(crate) async fn open_posted(&self, sid: &str) -> Result<usize> {
        let sid = sid.to_owned();
        self.query(move |r| {
            Ok(load(r, &sid)?
                .iter()
                .filter(|a| !a.question.blocking && a.question.status == Status::Open)
                .count())
        })
        .await
    }

    pub async fn question(&self, id: &str) -> Result<Asked> {
        let qid = id.to_owned();
        let found = self
            .query(move |r| {
                let opened = r.events_where(kind::REQUEST_OPENED, "$.request_id", &qid)?;
                let Some(e) = opened
                    .iter()
                    .find(|e| e.data.get("type") == Some(&json!("question")))
                else {
                    return Ok(None);
                };
                let asked = load(r, &e.aggregate_id)?
                    .into_iter()
                    .find(|a| a.question.id == qid);
                Ok(Some(asked))
            })
            .await?;
        match found {
            None => Err(Error::UnknownQuestion(id.to_owned())),
            Some(None) => Err(Error::QuestionClosed(
                "the session that asked the question has ended".into(),
            )),
            Some(Some(a)) => Ok(a),
        }
    }

    pub async fn answer_question(&self, id: &str, answer: &Value) -> Result<()> {
        let _serial = self.inner.question_lock.lock().await;
        let a = self.question(id).await?;
        let q = &a.question;
        if q.status != Status::Open {
            return Err(Error::QuestionClosed(closed_message(q).into()));
        }
        let answers = validate(&q.questions, answer).map_err(Error::Invalid)?;
        let reply = json!({"type":"answer", "value":answers});
        if self.live_question(q)? {
            let mut part = self
                .asks()
                .get(id)
                .and_then(|p| p.result.clone())
                .ok_or_else(|| {
                    Error::Unavailable("The asking turn is ending; retry after it ends".into())
                })?;
            part.data["data"]["output"] = json!(answers.to_string());
            part.data["data"]["metadata"] = json!({"answers":answers});
            self.append(vec![part, resolved(q, "answered", reply)])
                .await?;
            self.send_question_reply(id, Reply::Answer(answers), true);
            return Ok(());
        }
        let mut target = &q.session_id;
        if let Some(parent) = &a.parent_id {
            let events = self.read(|r| Ok(r.aggregate_of(parent, &[kind::TASK_UPDATED])?))?;
            if events.iter().any(|e| {
                e.stream_seq > q.seq
                    && e.data.pointer("/task/session_id").and_then(Value::as_str)
                        == Some(&q.session_id)
                    && matches!(
                        e.data.pointer("/task/status").and_then(Value::as_str),
                        Some("completed" | "failed" | "cancelled" | "stopped")
                    )
            }) {
                target = parent;
            }
        }
        let (text, desc) = note(id, &q.questions, answer);
        let text = if target == &q.session_id {
            text
        } else {
            format!(
                "Answer to a question from finished child session {} ({}):\n{text}",
                q.session_id, a.title
            )
        };
        let mut closed = resolved(q, "answered", reply);
        closed.aggregate_id.clone_from(target);
        let job = crate::Job {
            steer: true,
            synthetic: Some(crate::Synthetic {
                description: Some(desc),
                metadata: Some(
                    json!({"source":"question", "question_id":id, "session_id":q.session_id}),
                ),
            }),
            question_resolution: Some(closed),
            ..crate::Job::default()
        };
        if self
            .enqueue(target, &format!("answer:{id}"), &text, job, true)
            .await?
            == crate::Admission::Duplicate
        {
            return Err(Error::QuestionClosed(
                "the question was already resolved".into(),
            ));
        }
        Ok(())
    }

    fn live_question(&self, q: &Question) -> Result<bool> {
        if !q.blocking {
            return Ok(false);
        }
        let asks = self.asks();
        let pending = asks.get(&q.id).ok_or_else(|| {
            Error::Unavailable(
                "The asking turn is active in another client or is ending; retry after it ends"
                    .into(),
            )
        })?;
        Ok(!pending.cancel.is_cancelled())
    }

    pub async fn dismiss_question(&self, id: &str) -> Result<()> {
        let _serial = self.inner.question_lock.lock().await;
        let q = self.question(id).await?.question;
        if q.status != Status::Open {
            return Err(Error::QuestionClosed(closed_message(&q).into()));
        }
        self.live_question(&q)?;
        self.append(vec![resolved(&q, "dismissed", json!({"type":"cancel"}))])
            .await?;
        self.send_question_reply(
            id,
            Reply::Deny(Some("The user dismissed the question".into())),
            true,
        );
        Ok(())
    }

    pub async fn defer_question(&self, id: &str) -> Result<()> {
        let _serial = self.inner.question_lock.lock().await;
        let q = self.question(id).await?.question;
        if q.status != Status::Open {
            return Err(Error::QuestionClosed(closed_message(&q).into()));
        }
        if q.blocking {
            self.live_question(&q)?;
            self.append(vec![deferred(&q.session_id, id)]).await?;
            self.send_question_reply(id, Reply::Posted(id.to_owned()), true);
        }
        Ok(())
    }
}

fn resolved(q: &Question, reason: &str, reply: Value) -> NewEvent {
    NewEvent {
        id: format!("question:{}:closed", q.id),
        aggregate_id: q.session_id.clone(),
        kind: kind::REQUEST_RESOLVED.to_owned(),
        version: 1,
        data: json!({"request_id":q.id, "type":"question", "reply":reply, "reason":reason}),
    }
}

pub(crate) fn deferred(sid: &str, id: &str) -> NewEvent {
    crate::ev(sid, kind::REQUEST_DEFERRED, json!({"request_id":id}))
}
