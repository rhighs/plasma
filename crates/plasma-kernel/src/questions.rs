use aclp::events::{Interaction, InteractionResolvedParams};
use plasma_store::{Event, NewEvent, Reader};
use plasma_tools::Reply;
use serde_json::{Value, json};

use crate::{Error, Kernel, Lifecycle, Result, kind};

pub(crate) const MAX_POSTED: usize = 16;
const MAX_ANSWER: usize = 2000;
const MAX_NOTE: usize = 4000;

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
        match self.question.status {
            Status::Open => true,
            Status::Expired => !self.question.blocking && self.question.closed.is_none(),
            Status::Answered | Status::Cancelled => false,
        }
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
            kind::REQUEST_RESOLVED => {
                let rid = e.data.get("request_id").and_then(Value::as_str);
                let Some(q) = out
                    .iter_mut()
                    .find(|q| Some(q.id.as_str()) == rid && q.status == Status::Open)
                else {
                    continue;
                };
                q.status = match e.data.pointer("/reply/type").and_then(Value::as_str) {
                    Some("answer") => Status::Answered,
                    _ if e.data.get("reason").and_then(Value::as_str) == Some("expired") => {
                        Status::Expired
                    }
                    _ => Status::Cancelled,
                };
                q.closed = Some(e.created);
            }
            kind::TURN_FINISHED => {
                for q in out
                    .iter_mut()
                    .filter(|q| q.status == Status::Open && q.blocking)
                {
                    q.status = Status::Expired;
                    q.closed = Some(e.created);
                }
            }
            _ => {}
        }
    }
    out
}

const KINDS: [&str; 3] = [
    kind::REQUEST_OPENED,
    kind::REQUEST_RESOLVED,
    kind::TURN_FINISHED,
];

fn load(r: &Reader, sid: &str) -> Result<Vec<Asked>> {
    let Some(s) = r.session(sid)?.val else {
        return Ok(Vec::new());
    };
    let mut qs = fold(sid, &r.aggregate_of(sid, &KINDS)?);
    let posted = |q: &Question| q.status == Status::Open && !q.blocking;
    if s.parent_id.is_some() && qs.iter().any(posted) {
        let evs = r.events_where(kind::TASK_UPDATED, "$.task.session_id", sid)?;
        let done = evs
            .iter()
            .filter(|e| {
                e.data
                    .pointer("/task/status")
                    .and_then(Value::as_str)
                    .is_some_and(|s| matches!(s, "completed" | "failed" | "cancelled"))
            })
            .map(|e| e.stream_seq)
            .max();
        if let Some(done) = done {
            for q in qs.iter_mut().filter(|q| posted(q) && q.seq < done) {
                q.status = Status::Expired;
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
    for (i, q) in questions.as_array().into_iter().flatten().enumerate() {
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
        let key = if text.is_empty() {
            format!("q{i}")
        } else {
            text.to_owned()
        };
        out.insert(key, checked);
    }
    Ok(Value::Object(out))
}

fn note(id: &str, answers: &Value) -> (String, String) {
    let mut text = String::new();
    let mut first = String::new();
    for (q, a) in answers.as_object().into_iter().flatten() {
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
    if let Some((i, _)) = text.char_indices().nth(MAX_NOTE) {
        text.truncate(i);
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
        if q.blocking {
            if self.reply(id, Reply::Answer(answers)) {
                return Ok(());
            }
            return Err(Error::QuestionClosed(
                "the question is no longer waiting for an answer".into(),
            ));
        }
        let (text, desc) = note(id, &answers);
        let meta = json!({ "source": "question", "question_id": id });
        self.synthetic(
            &q.session_id,
            &format!("answer:{id}"),
            &text,
            Some(desc),
            Some(meta),
            true,
        )
        .await?;
        self.close_question(
            &a,
            "answered",
            json!({ "type": "answer", "value": answers }),
        )
        .await
    }

    pub async fn dismiss_question(&self, id: &str) -> Result<()> {
        let _serial = self.inner.question_lock.lock().await;
        let a = self.question(id).await?;
        let q = &a.question;
        let stale = q.status == Status::Expired && !q.blocking && q.closed.is_none();
        if q.status != Status::Open && !stale {
            return Err(Error::QuestionClosed(closed_message(q).into()));
        }
        if q.blocking {
            if self.reply(id, Reply::Cancel) {
                return Ok(());
            }
            return Err(Error::QuestionClosed(
                "the question expired: the turn that asked it has ended".into(),
            ));
        }
        self.close_question(&a, "dismissed", json!({ "type": "cancel" }))
            .await
    }

    async fn close_question(&self, a: &Asked, reason: &str, reply: Value) -> Result<()> {
        let q = &a.question;
        let response = match reason {
            "answered" => json!({ "status": "accepted", "value": reply["value"] }),
            _ => json!({ "status": "cancelled" }),
        };
        let closed = NewEvent {
            id: format!("question:{}:closed", q.id),
            aggregate_id: q.session_id.clone(),
            kind: kind::REQUEST_RESOLVED.to_owned(),
            version: 1,
            data: json!({ "request_id": q.id, "type": "question", "reply": reply, "reason": reason }),
        };
        match self.append(vec![closed]).await {
            Err(Error::Store(plasma_store::Error::Duplicate(_))) => {
                return Err(Error::QuestionClosed(
                    "the question was already answered".into(),
                ));
            }
            r => r?,
        };
        self.emit(
            &q.session_id,
            Lifecycle::InteractionResolved(InteractionResolvedParams {
                session_id: q.session_id.clone(),
                run_id: q.turn_id.clone(),
                agent_id: None,
                request_id: Some(q.id.clone()),
                interaction: Interaction::Question {
                    message: q.questions.to_string(),
                },
                response,
            }),
        );
        Ok(())
    }
}
