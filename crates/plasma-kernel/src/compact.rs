use futures_util::StreamExt;
use plasma_provider::{Clear, Delta, Finish, Message, ModelRequest, Part, Role, Usage, Wire};
use plasma_tools::Output;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::history::{self, BATCH, KEEP, KEPT_TOOLS, UNCHANGED};
use crate::turn::usage_json;
use crate::{Kernel, Resolved, Result, ev, id, kind};

const BUFFER: u64 = 33_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buffer {
    Tokens(u64),
    Percent(u8),
    At(u8),
}

impl Default for Buffer {
    fn default() -> Self {
        Self::Tokens(BUFFER)
    }
}

impl Buffer {
    pub fn tokens(self, window: u64) -> u64 {
        match self {
            Self::Tokens(n) => n,
            Self::Percent(p) => window / 100 * u64::from(p),
            Self::At(p) => window - window / 100 * u64::from(p),
        }
    }

    pub(crate) fn auto_compact_pct(self, window: u64) -> u8 {
        match self {
            Self::At(p) => p,
            Self::Percent(p) => 100u8.saturating_sub(p),
            Self::Tokens(n) => {
                let pct = window.saturating_sub(n).saturating_mul(100) / window.max(1);
                u8::try_from(pct.min(100)).unwrap_or(100)
            }
        }
    }

    pub fn at(s: &str) -> std::result::Result<Self, crate::Error> {
        let s = s.trim();
        s.strip_suffix('%')
            .and_then(|p| p.trim().parse::<u8>().ok())
            .filter(|p| (50..=95).contains(p))
            .map(Self::At)
            .ok_or_else(|| {
                crate::Error::Config(format!(
                    "[compaction] at `{s}` is a percentage of the window from 50% to 95%, such as \"80%\""
                ))
            })
    }
}

impl std::str::FromStr for Buffer {
    type Err = crate::Error;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let s = s.trim();
        let bad = || {
            crate::Error::Config(format!(
                "compaction buffer `{s}` is a token count such as 30000 or a percentage from 1% to 90%"
            ))
        };
        if let Some(p) = s.strip_suffix('%') {
            return p
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|p| (1..=90).contains(p))
                .map(Self::Percent)
                .ok_or_else(bad);
        }
        s.parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .map(Self::Tokens)
            .ok_or_else(bad)
    }
}

const PROMPT: &str = "Summarize this session so far so the work can continue from the summary alone. Do not call tools. Use these sections: Goal; Decisions; Files touched (paths and what changed); Current state; Open tasks; Next step. Quote exact paths, names, commands and errors. Stay under 2000 tokens.";

pub(crate) fn clear(m: &Resolved) -> Option<Clear> {
    (m.provider.wire_of(&m.id) == Wire::Anthropic && m.id.starts_with("claude-")).then(|| Clear {
        keep: u32::try_from(KEEP).unwrap_or(u32::MAX),
        batch: u32::try_from(BATCH).unwrap_or(u32::MAX),
        exclude: KEPT_TOOLS.map(str::to_owned).to_vec(),
    })
}

impl Kernel {
    pub(crate) async fn history(
        &self,
        sid: &str,
        m: &Resolved,
    ) -> Result<(Vec<Message>, i64, Option<Value>)> {
        self.history_with(sid, m, clear(m).is_none()).await
    }

    async fn history_with(
        &self,
        sid: &str,
        m: &Resolved,
        local: bool,
    ) -> Result<(Vec<Message>, i64, Option<Value>)> {
        let sid = sid.to_owned();
        let model = m.full.clone();
        self.query(move |r| {
            let s = r.messages_since_compaction(&sid)?;
            Ok((
                history::request(&s.val, local, &model),
                s.at,
                history::last_state_key(&s.val),
            ))
        })
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal turn boundary passes step metadata without allocating a wrapper struct"
    )]
    pub(crate) async fn compact_after(
        &self,
        sid: &str,
        turn_id: &str,
        step: &mut u32,
        m: &Resolved,
        req: &ModelRequest,
        at: i64,
        u: &Usage,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let new = {
            let sid = sid.to_owned();
            self.query(move |r| Ok(r.messages_after(&sid, at)?.val))
                .await?
        };
        let growth = history::growth(&req.messages, &new, clear(m).is_none(), &m.full);
        let used = u
            .input
            .saturating_add(u.cache_read)
            .saturating_add(u.cache_write)
            .saturating_add(growth);
        let window = m.provider.spec(&m.id).context.map_or(200_000, u64::from);
        if used.saturating_add(self.compaction_buffer().tokens(window)) <= window {
            return Ok(false);
        }
        self.summarize(
            sid,
            turn_id,
            step,
            &id("msg"),
            m,
            req,
            "auto",
            json!({}),
            cancel,
        )
        .await
    }

    pub(crate) async fn compact_now(
        &self,
        sid: &str,
        turn_id: &str,
        step: &mut u32,
        m: &Resolved,
        req: &ModelRequest,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        self.summarize(
            sid,
            turn_id,
            step,
            &id("msg"),
            m,
            req,
            "self",
            json!({}),
            cancel,
        )
        .await
    }

    pub(crate) async fn compact_overflow(
        &self,
        sid: &str,
        turn_id: &str,
        step: &mut u32,
        m: &Resolved,
        req: &ModelRequest,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        self.summarize(
            sid,
            turn_id,
            step,
            &id("msg"),
            m,
            req,
            "overflow",
            json!({}),
            cancel,
        )
        .await
    }

    pub(crate) async fn compact_turn(
        &self,
        sid: &str,
        cid: &str,
        request_id: Option<&str>,
        acp_prompt: Option<&Value>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let turn_id = id("turn");
        let started = if let Some(rid) = request_id {
            plasma_store::NewEvent {
                id: format!("compact:{sid}:{rid}"),
                aggregate_id: sid.to_owned(),
                kind: kind::TURN_STARTED.to_owned(),
                version: 1,
                data: json!({ "turn_id": turn_id, "kind": "compact", "request_id": rid }),
            }
        } else {
            ev(
                sid,
                kind::TURN_STARTED,
                json!({ "turn_id": turn_id, "kind": "compact" }),
            )
        };
        let s = self.session(sid)?;
        self.append(vec![
            started,
            ev(
                sid,
                kind::SESSION_UPDATED,
                json!({ "status": "running", "claim": { "epoch": self.inner.epoch, "turn_id": turn_id } }),
            ),
        ])
        .await?;
        let res = match self.model_for(&s).await {
            Ok(m) => {
                async {
                    let (system, tools) = self.prefix(&s)?;
                    let mut req = ModelRequest {
                        model: m.id.clone(),
                        system: Some(system),
                        messages: Vec::new(),
                        tools,
                        max_tokens: None,
                        effort: None,
                        budget: None,
                        clear: clear(&m),
                        cache_key: Some(sid.to_owned()),
                    };
                    m.provider.tune(&mut req, &m.effort);
                    let mut step = 0;
                    let mut origin = json!({});
                    if let Some(rid) = request_id {
                        origin["request_id"] = json!(rid);
                    }
                    if let Some(p) = acp_prompt {
                        origin["acp_prompt"] = p.clone();
                    }
                    self.summarize(
                        sid, &turn_id, &mut step, cid, &m, &req, "manual", origin, cancel,
                    )
                    .await
                    .map(|_| ())
                }
                .await
            }
            Err(e) => Err(e),
        };
        if let Some(run) = self.runs().get_mut(sid) {
            run.cancel = None;
        }
        let mut done = json!({
            "turn_id": turn_id,
            "reason": if cancel.is_cancelled() { "interrupted" } else { "stop" },
        });
        if let Some(rid) = request_id {
            done["request_id"] = json!(rid);
        }
        if let Err(e) = &res {
            done["reason"] = json!("failed");
            done["error"] = json!(e.to_string());
        }
        self.append_ending(vec![
            ev(sid, kind::TURN_FINISHED, done),
            ev(sid, kind::SESSION_UPDATED, json!({ "status": "idle" })),
        ])
        .await?;
        res
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper carries step, model, request, and cancellation context from both auto and manual triggers"
    )]
    async fn summarize(
        &self,
        sid: &str,
        turn_id: &str,
        step: &mut u32,
        cid: &str,
        m: &Resolved,
        req: &ModelRequest,
        reason: &str,
        mut origin: Value,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let overflow = reason == "overflow";
        let (mut messages, _, _) = self
            .history_with(sid, m, overflow || clear(m).is_none())
            .await?;
        if messages.is_empty() {
            return Ok(false);
        }
        history::push(
            &mut messages,
            Role::User,
            vec![Part::Text(PROMPT.to_owned())],
        );
        let req = ModelRequest {
            messages,
            clear: if overflow { None } else { req.clear.clone() },
            ..req.clone()
        };
        *step += 1;
        let step_ref = json!({ "turn_id": turn_id, "step": *step, "message_id": cid, "model": m.full, "compaction": true });
        self.append(vec![ev(sid, kind::STEP_STARTED, step_ref.clone())])
            .await?;
        let mut text = String::new();
        let mut usage = None;
        let mut finish = None;
        let call = async {
            let mut s = plasma_provider::stream(
                &self.inner.http,
                &m.provider,
                m.key.as_ref(),
                &req,
                self.inner.cfg.idle,
            )
            .await?;
            while let Some(d) = s.next().await {
                match d? {
                    Delta::Text(t) => text.push_str(&t),
                    Delta::Usage(u) => usage = Some(u),
                    Delta::Finish(f) => finish = Some(f),
                    _ => {}
                }
            }
            Ok::<_, plasma_provider::Error>(())
        };
        let res = tokio::select! {
            biased;
            () = cancel.cancelled() => Err(None),
            r = call => r.map_err(Some),
        };
        let mut data = step_ref;
        data["usage"] = json!(usage.as_ref().map(usage_json));
        data["cost"] = json!(usage.and_then(|u| m.provider.price(&m.id).map(|p| u.cost(&p))));
        let summary = text.trim();
        let (evs, err) = match res {
            Ok(()) if finish == Some(Finish::Stop) && !summary.is_empty() => {
                data["finish"] = json!("stop");
                origin["id"] = json!(cid);
                origin["summary"] = json!(summary);
                origin["reason"] = json!(reason);
                (
                    vec![
                        ev(sid, kind::SESSION_COMPACTED, origin),
                        ev(sid, kind::STEP_FINISHED, data),
                    ],
                    None,
                )
            }
            r => {
                let (msg, err) = match r {
                    Err(Some(e)) => (e.to_string(), Some(crate::Error::Provider(e))),
                    Err(None) => ("Step interrupted".to_owned(), None),
                    Ok(()) => {
                        let msg = if finish != Some(Finish::Stop) {
                            format!("summary did not finish with stop: {finish:?}")
                        } else {
                            "empty summary".to_owned()
                        };
                        (msg.clone(), Some(crate::Error::Invalid(msg)))
                    }
                };
                data["error"] = json!(msg);
                data["aborted"] = json!(cancel.is_cancelled());
                (vec![ev(sid, kind::STEP_FAILED, data)], err)
            }
        };
        let compacted = err.is_none()
            && !cancel.is_cancelled()
            && finish == Some(Finish::Stop)
            && !summary.is_empty();
        self.append(evs).await?;
        if reason == "manual"
            && !cancel.is_cancelled()
            && let Some(err) = err
        {
            return Err(err);
        }
        Ok(compacted)
    }

    pub(crate) async fn unchanged(
        &self,
        sid: &str,
        name: &str,
        args: &Value,
        res: std::result::Result<Output, plasma_tools::Error>,
    ) -> std::result::Result<Output, plasma_tools::Error> {
        let (Ok(o), "read", None, None, Some(path)) = (
            &res,
            name,
            args.get("offset"),
            args.get("limit"),
            args.get("path").and_then(Value::as_str),
        ) else {
            return res;
        };
        let (sid, path, text) = (sid.to_owned(), path.to_owned(), o.text.clone());
        let step = self
            .query(move |r| {
                let tail = r.recent_tools(&sid, KEEP)?;
                history::read_before(&tail, &path, &text)
                    .map(|ord| r.steps_through(&sid, ord))
                    .transpose()
                    .map_err(Into::into)
            })
            .await;
        match step {
            Ok(Some(n)) => Ok(Output {
                text: format!("{UNCHANGED} {n}; refer to that output."),
                file: o.file.clone(),
                ..Output::default()
            }),
            _ => res,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Buffer;

    #[test]
    fn a_buffer_is_tokens_or_a_percentage_of_the_window() {
        assert_eq!("30000".parse().ok(), Some(Buffer::Tokens(30_000)));
        assert_eq!("20%".parse().ok(), Some(Buffer::Percent(20)));
        assert_eq!(" 5 % ".parse().ok(), Some(Buffer::Percent(5)));
        assert_eq!(Buffer::default().tokens(200_000), 33_000);
        assert_eq!(Buffer::Percent(20).tokens(200_000), 40_000);
        assert_eq!(Buffer::Tokens(1_000).tokens(200_000), 1_000);
    }

    #[test]
    fn a_bad_buffer_is_a_typed_error() {
        for s in ["", "0", "0%", "91%", "150%", "-5", "12.5%", "abc", "%"] {
            assert!(
                matches!(s.parse::<Buffer>(), Err(crate::Error::Config(_))),
                "{s}"
            );
        }
    }

    #[test]
    fn clear_uses_per_model_wire_of() {
        use plasma_provider::{Auth, Effort, Model, Provider, Reasoning, Wire};

        let provider = Provider {
            name: "gateway".into(),
            wire: Wire::OpenaiChat,
            base_url: "http://127.0.0.1:9/v1".into(),
            auth: Auth::None,
            headers: Vec::new(),
            models: vec![
                Model {
                    id: "claude-sonnet-4-5".into(),
                    wire: Some(Wire::Anthropic),
                    ..Model::default()
                },
                Model {
                    id: "gpt-4o".into(),
                    ..Model::default()
                },
            ],
            reasoning: Reasoning::default(),
        };
        let claude = crate::Resolved {
            provider: provider.clone(),
            id: "claude-sonnet-4-5".into(),
            full: "gateway/claude-sonnet-4-5".into(),
            effort: Effort::HIGH,
            key: None,
        };
        let gpt = crate::Resolved {
            provider,
            id: "gpt-4o".into(),
            full: "gateway/gpt-4o".into(),
            effort: Effort::HIGH,
            key: None,
        };
        assert!(super::clear(&claude).is_some());
        assert!(super::clear(&gpt).is_none());
    }
}
