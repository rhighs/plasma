use std::collections::HashMap;

use plasma_provider::{Part, Role, Style, Wire};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{Kernel, Result, compact, history, prompt, session_inspect};

#[derive(Debug, Serialize)]
pub struct ContextBreakdown {
    pub limit: ContextLimit,
    pub total: u64,
    pub estimated: bool,
    pub categories: Vec<ContextCategory>,
}

#[derive(Debug, Serialize)]
pub struct ContextLimit {
    pub context: u64,
}

#[derive(Debug, Serialize)]
pub struct ContextCategory {
    pub category: &'static str,
    pub tokens: u64,
    pub items: Vec<ContextItem>,
}

#[derive(Debug, Serialize)]
pub struct ContextItem {
    pub label: String,
    pub tokens: u64,
}

impl ContextCategory {
    fn new(category: &'static str) -> Self {
        Self {
            category,
            tokens: 0,
            items: Vec::new(),
        }
    }

    fn add(&mut self, label: String, tokens: u64) {
        if tokens == 0 {
            return;
        }
        self.tokens += tokens;
        self.items.push(ContextItem { label, tokens });
    }
}

impl Kernel {
    /// Estimates the retained request without running tools, compacting, or authenticating.
    pub async fn context(&self, sid: &str) -> Result<ContextBreakdown> {
        let s = self.session(sid)?;
        let model = self
            .selected_for(&s)?
            .map(|m| self.describe_model(&m))
            .transpose()?;
        let sid = sid.to_owned();
        let stored = self.query(move |r| Ok(r.messages(&sid)?.val)).await?;
        let messages = history::request(
            &stored,
            model.as_ref().is_none_or(|m| compact::clear(m).is_none()),
            model.as_ref().map_or("", |m| m.full.as_str()),
        );
        let (system, tools) = self.prefix(&s)?;
        let mut instructions = ContextCategory::new("instructions");
        instructions.add("System prompt".into(), tokens(&system));
        let mut definitions = ContextCategory::new("tool_definitions");
        for tool in tools {
            definitions.add(
                tool.name.clone(),
                tokens(&tool.name) + tokens(&tool.description) + tokens(&tool.schema.to_string()),
            );
        }
        let mut attachments = HashMap::new();
        for part in stored
            .iter()
            .flat_map(|m| &m.parts)
            .filter(|p| p.kind == "file")
        {
            let path = part.data["path"].as_str().unwrap_or_default();
            let text = part.data["text"].as_str().unwrap_or_default();
            attachments.insert(format!("<file path=\"{path}\">\n{text}\n</file>"), path);
        }
        let calls: HashMap<_, _> = messages
            .iter()
            .flat_map(|m| &m.parts)
            .filter_map(|p| match p {
                Part::ToolCall {
                    id, name, input, ..
                } => Some((id.as_str(), (name.as_str(), input))),
                _ => None,
            })
            .collect();
        let mut conversation = ContextCategory::new("conversation");
        let mut files = ContextCategory::new("files");
        let mut results = ContextCategory::new("tool_results");
        let mut reasoning = ContextCategory::new("reasoning");
        let last_user = messages.iter().rposition(|m| {
            m.role == Role::User && m.parts.iter().any(|p| matches!(p, Part::Text(_)))
        });
        let last_assistant = messages.iter().rposition(|m| m.role == Role::Assistant);
        for (i, message) in messages.iter().enumerate() {
            let mut response_reasoning = false;
            let label = format!(
                "{} {}",
                match message.role {
                    Role::User => "User",
                    Role::Assistant => "Assistant",
                },
                i + 1
            );
            for part in &message.parts {
                match part {
                    Part::Text(text) => {
                        if let Some(path) = attachments.get(text) {
                            files.add((*path).to_owned(), tokens(text));
                        } else {
                            conversation.add(label.clone(), tokens(text));
                        }
                    }
                    Part::ToolCall { name, input, .. } => conversation.add(
                        format!("{label}: {name}"),
                        tokens(name) + tokens(&input.to_string()),
                    ),
                    Part::ToolResult {
                        id,
                        output,
                        is_error,
                        ..
                    } => {
                        let (name, input) = calls
                            .get(id.as_str())
                            .copied()
                            .unwrap_or(("tool", &Value::Null));
                        if name == "read" && !is_error {
                            files.add(
                                input["path"].as_str().unwrap_or("read").to_owned(),
                                tokens(output),
                            );
                        } else {
                            let output = if *is_error
                                && model.as_ref().is_some_and(|m| {
                                    m.provider.wire_of(&m.id) == Wire::OpenaiChat
                                        && m.provider.reasoning.style != Style::Openrouter
                                }) {
                                format!("ERROR: {output}")
                            } else {
                                output.clone()
                            };
                            results.add(format!("{name} ({id})"), tokens(&output));
                        }
                    }
                    Part::Reasoning { text, signature } => {
                        let retained =
                            model
                                .as_ref()
                                .is_some_and(|m| match m.provider.wire_of(&m.id) {
                                    Wire::Anthropic | Wire::Gemini => signature.is_some(),
                                    Wire::OpenaiResponses => {
                                        message.role == Role::Assistant
                                            && i > last_user.unwrap_or(0)
                                            && signature.is_some()
                                            && !response_reasoning
                                    }
                                    Wire::OpenaiChat => {
                                        m.provider.reasoning.style != Style::Openrouter
                                            && last_assistant == Some(i)
                                            && last_user.is_none_or(|u| i > u)
                                    }
                                });
                        if retained {
                            reasoning.add(label.clone(), tokens(text));
                            response_reasoning = true;
                        }
                    }
                    Part::Redacted(data) => {
                        if model
                            .as_ref()
                            .is_some_and(|m| m.provider.wire == Wire::Anthropic)
                        {
                            reasoning.add(label.clone(), tokens(data));
                        }
                    }
                }
            }
        }
        let categories = vec![
            instructions,
            definitions,
            conversation,
            files,
            results,
            reasoning,
        ];
        Ok(ContextBreakdown {
            limit: ContextLimit {
                context: model
                    .as_ref()
                    .and_then(|m| m.provider.spec(&m.id).context)
                    .map_or(0, u64::from),
            },
            total: categories.iter().map(|c| c.tokens).sum(),
            estimated: true,
            categories,
        })
    }

    /// The session snapshot the `/inspect` dashboard and the `session_inspect`
    /// tool share: effective model, context, tools visible to the model with
    /// their source and permission, and MCP server state.
    pub async fn inspect_snapshot(&self, sid: &str) -> Result<Value> {
        let s = self.session(sid)?;
        let model = s
            .model
            .as_deref()
            .or(self.inner.cfg.model.as_deref())
            .map(|m| {
                let (model, variant) = m.split_once('#').map_or((m, None), |(a, b)| (a, Some(b)));
                let (provider, id) = model.split_once('/').unwrap_or(("", model));
                let mut r = json!({ "id": id, "providerID": provider });
                if let Some(effort) = variant {
                    r["variant"] = json!(effort);
                }
                r
            });
        let rules = self.rules(sid, &s.directory)?;
        let (_, tools) = self.prefix(&s)?;
        let tool_list: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "source": session_inspect::classify(&t.name),
                    "permission": rules.effective(&t.name, "*"),
                })
            })
            .collect();
        Ok(json!({
            "model": model,
            "context": self.context(sid).await?,
            "tools": tool_list,
            "servers": self
                .inner
                .mcp
                .status()
                .into_iter()
                .map(|st| {
                    json!({
                        "name": st.name,
                        "state": st.state,
                        "error": st.error,
                        "transport": st.transport,
                        "tools": st.tools,
                        "tokens": st.tokens,
                        "protocol": st.protocol,
                    })
                })
                .collect::<Vec<_>>(),
        }))
    }

    /// The model-visible tools for one session: name, source and effective
    /// permission. Backs the Tools tab of `/inspect` and `session.tools`.
    pub async fn inspect_tools(&self, sid: &str) -> Result<Value> {
        let s = self.session(sid)?;
        let rules = self.rules(sid, &s.directory)?;
        let (_, tools) = self.prefix(&s)?;
        Ok(json!({
            "tools": tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "source": session_inspect::classify(&t.name),
                        "permission": rules.effective(&t.name, "*"),
                    })
                })
                .collect::<Vec<_>>(),
        }))
    }
}

fn tokens(text: &str) -> u64 {
    prompt::estimate(text) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, NewSession, kind};
    use serde_json::json;

    type Test = std::result::Result<(), Box<dyn std::error::Error>>;

    async fn message(k: &Kernel, sid: &str, role: &str, parts: Vec<(&str, Value)>) -> Result<()> {
        let id = crate::id("context");
        let mut events = vec![crate::ev(
            sid,
            kind::MESSAGE_CREATED,
            json!({
                "id": id, "role": role, "model": "test/m"
            }),
        )];
        events.extend(parts.into_iter().map(|(kind, data)| {
            crate::ev(
                sid,
                crate::kind::MESSAGE_PART_UPDATED,
                json!({
                    "message_id": id, "id": crate::id("context"), "kind": kind, "data": data
                }),
            )
        }));
        k.append(events).await?;
        Ok(())
    }

    fn category<'a>(
        b: &'a ContextBreakdown,
        name: &str,
    ) -> std::result::Result<&'a ContextCategory, Box<dyn std::error::Error>> {
        b.categories
            .iter()
            .find(|c| c.category == name)
            .ok_or_else(|| format!("missing category {name}").into())
    }

    #[tokio::test]
    async fn compaction_replaces_source_and_files_count_once() -> Test {
        let dir = tempfile::tempdir()?;
        let mut cfg = Config::new(Vec::new(), dir.path().join("creds"));
        cfg.hooks.clear();
        let k = Kernel::open(dir.path(), cfg)?;
        let sid = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        message(
            &k,
            &sid,
            "user",
            vec![("text", json!({"text": "discarded".repeat(1000)}))],
        )
        .await?;
        k.append(vec![crate::ev(
            &sid,
            kind::SESSION_COMPACTED,
            json!({
                "id": "summary", "summary": "retained summary", "reason": "manual"
            }),
        )])
        .await?;
        message(
            &k,
            &sid,
            "user",
            vec![
                ("text", json!({"text": "next"})),
                (
                    "file",
                    json!({"path": "src/main.rs", "text": "fn main() {}"}),
                ),
            ],
        )
        .await?;
        let before = k.read(|r| Ok(r.head()?))?;
        let b = k.context(&sid).await?;
        assert_eq!(
            category(&b, "conversation")?.tokens,
            tokens("This session continues from a summary of earlier work:\n\nretained summary")
                + tokens("next")
        );
        let files = category(&b, "files")?;
        assert_eq!(files.items.len(), 1);
        assert_eq!(files.items[0].label, "src/main.rs");
        assert_eq!(
            files.tokens,
            tokens("<file path=\"src/main.rs\">\nfn main() {}\n</file>")
        );
        assert_eq!(k.read(|r| Ok(r.head()?))?, before);
        assert_eq!(k.read(|r| Ok(r.messages(&sid)?.val))?.len(), 3);
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn cleared_tool_output_is_not_counted_in_full() -> Test {
        let dir = tempfile::tempdir()?;
        let mut cfg = Config::new(Vec::new(), dir.path().join("creds"));
        cfg.hooks.clear();
        let k = Kernel::open(dir.path(), cfg)?;
        let sid = k
            .create(NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        for i in 0..41 {
            message(&k, &sid, "assistant", vec![("tool", json!({
                "call_id": format!("c{i}"), "name": "read", "input": {"path": format!("f{i}")},
                "output": "x".repeat(4000), "status": "completed"
            }))]).await?;
        }
        let b = k.context(&sid).await?;
        let files = category(&b, "files")?;
        assert_eq!(files.items.len(), 41);
        let cleared = (41 - history::KEEP) / history::BATCH * history::BATCH;
        assert!(files.items[..cleared].iter().all(|i| i.tokens < 1000));
        assert!(files.items[cleared..].iter().all(|i| i.tokens == 1000));
        assert_eq!(category(&b, "tool_results")?.tokens, 0);
        assert_eq!(b.total, b.categories.iter().map(|c| c.tokens).sum::<u64>());
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn reasoning_follows_provider_retention_not_signature_size() -> Test {
        use plasma_provider::{Auth, Model, Provider, Reasoning};

        for wire in [Wire::Anthropic, Wire::OpenaiResponses, Wire::OpenaiChat] {
            let dir = tempfile::tempdir()?;
            let mut cfg = Config::new(Vec::new(), dir.path().join("creds"));
            cfg.model = Some("test/m".into());
            cfg.hooks.clear();
            cfg.providers = vec![Provider {
                name: "test".into(),
                wire,
                base_url: "http://127.0.0.1:1".into(),
                auth: Auth::None,
                headers: Default::default(),
                models: vec![Model {
                    id: "m".into(),
                    ..Default::default()
                }],
                reasoning: Reasoning::default(),
            }];
            let k = Kernel::open(dir.path(), cfg)?;
            let sid = k
                .create(NewSession {
                    directory: dir.path().display().to_string(),
                    ..Default::default()
                })
                .await?;
            message(
                &k,
                &sid,
                "user",
                vec![("text", json!({"text": "question"}))],
            )
            .await?;
            message(
                &k,
                &sid,
                "assistant",
                vec![
                    (
                        "reasoning",
                        json!({"text": "plan", "signature": "opaque".repeat(1000)}),
                    ),
                    ("text", json!({"text": "answer"})),
                ],
            )
            .await?;
            assert_eq!(category(&k.context(&sid).await?, "reasoning")?.tokens, 1);
            message(
                &k,
                &sid,
                "user",
                vec![("text", json!({"text": "new question"}))],
            )
            .await?;
            assert_eq!(
                category(&k.context(&sid).await?, "reasoning")?.tokens,
                u64::from(wire == Wire::Anthropic)
            );
            k.shutdown().await;
        }
        Ok(())
    }
}
