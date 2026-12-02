//! The team board: one message board per agent tree, kept on the root
//! session's log so a restart replays it. Any agent in the tree posts and
//! reads; a post addressed to `@lead` wakes the root session, and one
//! addressed to a running teammate by name reaches it at its next step.
//! Nothing polls: delivery rides the same queue as task notifications.

use std::collections::{HashMap, HashSet};

use plasma_provider::Tool;
use plasma_store::Event;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::task::{self, Task};
use crate::{Job, Kernel, Synthetic, ev, id, kind, now};

pub(crate) const NAME: &str = "board";
/// What the root session answers to.
pub const LEAD: &str = "lead";
/// Addresses the lead and every running teammate.
const ALL: &str = "all";
const TEXT_CAP: usize = 4_000;
const READ_CAP: usize = 20;

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.into(),
        description: "Team message board shared by every agent in this run. `post` a short update, claim, handoff or question; `to` names teammates (`lead`, an agent name, or `all`) and wakes them. `read` lists recent posts.".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "action": { "enum": ["post", "read"] },
                "text": { "type": "string" },
                "to": { "type": "array", "items": { "type": "string" } },
                "channel": { "type": "string", "description": "Topic, default `general`" },
                "since": { "type": "integer", "description": "Read posts after this number" }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Post {
    pub seq: u64,
    pub from: String,
    #[serde(default)]
    pub to: Vec<String>,
    pub channel: String,
    pub text: String,
    pub at: i64,
}

/// Every post on a root session's log, oldest first.
pub fn posts(evs: &[Event]) -> Vec<Post> {
    evs.iter()
        .filter(|e| e.kind == kind::BOARD_POSTED)
        .filter_map(|e| Post::deserialize(e.data.get("post")?).ok())
        .collect()
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Call {
    Post {
        text: String,
        #[serde(default)]
        to: Vec<String>,
        channel: Option<String>,
    },
    Read {
        channel: Option<String>,
        since: Option<u64>,
    },
}

fn clip(s: &str) -> String {
    match s.char_indices().nth(TEXT_CAP) {
        Some((i, _)) => format!("{}… (clipped)", &s[..i]),
        None => s.to_owned(),
    }
}

fn norm(name: &str) -> String {
    name.trim().trim_start_matches('@').to_ascii_lowercase()
}

fn norm_channel(name: &str) -> Option<String> {
    let c = name.trim().trim_start_matches('#').to_ascii_lowercase();
    (!c.is_empty()).then_some(c)
}

/// The name a task answers to on the board.
pub fn task_name(t: &Task) -> String {
    [
        t.slug.as_deref(),
        t.agent.as_deref(),
        Some(t.title.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty())
    .unwrap_or(&t.id)
    .to_owned()
}

pub fn render(p: &Post) -> String {
    let to = if p.to.is_empty() {
        String::new()
    } else {
        format!(" to=\"{}\"", p.to.join(","))
    };
    format!(
        "<board-post n=\"{}\" from=\"{}\"{to} channel=\"#{}\">{}</board-post>",
        p.seq, p.from, p.channel, p.text
    )
}

type ToolRes = std::result::Result<plasma_tools::Output, plasma_tools::Error>;

fn failed(e: impl std::fmt::Display) -> plasma_tools::Error {
    plasma_tools::Error::Failed(e.to_string())
}

/// Walks `parent_id` links in `r` to find the root of `sid`'s agent tree.
pub(crate) fn tree_root_in(r: &plasma_store::Reader, sid: &str) -> plasma_store::Result<String> {
    let mut cur = sid.to_owned();
    for _ in 0..64 {
        let Some(parent) = r.session(&cur)?.val.and_then(|s| s.parent_id) else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent;
    }
    Ok(cur)
}

impl Kernel {
    /// The root of `sid`'s agent tree.
    pub(crate) fn tree_root(&self, sid: &str) -> crate::Result<String> {
        self.session(sid)?;
        self.read(|r| Ok(tree_root_in(r, sid)?))
    }

    /// Every agent task in the tree under `root`, newest snapshot per child
    /// session, protected against cyclic or duplicate links.
    pub(crate) async fn team(&self, root: &str) -> crate::Result<Vec<Task>> {
        let reader = self.reader().await?;
        let mut by_session: HashMap<String, usize> = HashMap::new();
        let mut out: Vec<Task> = Vec::new();
        let mut seen = HashSet::from([root.to_owned()]);
        let mut frontier = vec![root.to_owned()];
        while let Some(parent) = frontier.pop() {
            let log = reader.aggregate_of(&parent, &[kind::TASK_UPDATED])?;
            for t in task::fold(&log)
                .into_iter()
                .filter(|t| t.kind != "shell" && !t.session_id.is_empty())
            {
                if seen.insert(t.session_id.clone()) {
                    frontier.push(t.session_id.clone());
                }
                match by_session.get(&t.session_id).copied() {
                    Some(idx) if t.updated >= out[idx].updated => out[idx] = t,
                    Some(_) => {}
                    None => {
                        by_session.insert(t.session_id.clone(), out.len());
                        out.push(t);
                    }
                }
            }
            if out.len() > 512 {
                break;
            }
        }
        Ok(out)
    }

    pub(crate) async fn board_tool(&self, sid: &str, input: Value) -> ToolRes {
        let call: Call = serde_json::from_value(input).map_err(|_| {
            plasma_tools::Error::Args(
                "use post with text (and optional to, channel) or read (optional channel, since)"
                    .into(),
            )
        })?;
        let root = self.tree_root(sid).map_err(failed)?;
        match call {
            Call::Read { channel, since } => {
                let reader = self.reader().await.map_err(failed)?;
                let log = reader
                    .aggregate_of(&root, &[kind::BOARD_POSTED])
                    .map_err(failed)?;
                drop(reader);
                let all = posts(&log);
                let channel = channel.as_deref().and_then(norm_channel);
                let picked: Vec<&Post> = all
                    .iter()
                    .filter(|p| since.is_none_or(|n| p.seq > n))
                    .filter(|p| channel.as_ref().is_none_or(|c| &p.channel == c))
                    .collect();
                let skip = picked.len().saturating_sub(READ_CAP);
                let text = if picked.is_empty() {
                    "No posts.".to_owned()
                } else {
                    let mut lines: Vec<String> = picked[skip..].iter().map(|p| render(p)).collect();
                    if skip > 0 {
                        lines.insert(0, format!("({skip} older posts omitted; pass since)"));
                    }
                    lines.join("\n")
                };
                Ok(plasma_tools::Output {
                    text,
                    ..plasma_tools::Output::default()
                })
            }
            Call::Post { text, to, channel } => {
                let text = text.trim();
                if text.is_empty() {
                    return Err(plasma_tools::Error::Args("text is empty".into()));
                }
                let team = self.team(&root).await.map_err(failed)?;
                let from = if sid == root {
                    LEAD.to_owned()
                } else {
                    team.iter()
                        .find(|t| t.session_id == sid)
                        .map_or_else(|| sid.to_owned(), task_name)
                };
                let to: Vec<String> = to
                    .iter()
                    .map(|n| norm(n))
                    .filter(|n| !n.is_empty())
                    .collect();
                let post = {
                    let _guard = self.inner.board_lock.lock().await;
                    let reader = self.reader().await.map_err(failed)?;
                    let log = reader
                        .aggregate_of(&root, &[kind::BOARD_POSTED])
                        .map_err(failed)?;
                    drop(reader);
                    let all = posts(&log);
                    let post = Post {
                        seq: all.last().map_or(1, |p| p.seq + 1),
                        from: from.clone(),
                        to: to.clone(),
                        channel: channel
                            .as_deref()
                            .and_then(norm_channel)
                            .unwrap_or_else(|| "general".into()),
                        text: clip(text),
                        at: now(),
                    };
                    self.append(vec![ev(&root, kind::BOARD_POSTED, json!({ "post": post }))])
                        .await
                        .map_err(failed)?;
                    post
                };
                let report = self.deliver(sid, &root, &team, &post).await;
                Ok(plasma_tools::Output {
                    text: format!("Posted #{} as {from}. {report}", post.seq),
                    ..plasma_tools::Output::default()
                })
            }
        }
    }

    /// Queues `post` for each addressee other than the sender; returns what
    /// happened in one line.
    async fn deliver(&self, sender: &str, root: &str, team: &[Task], post: &Post) -> String {
        let everyone = post.to.iter().any(|n| n == ALL);
        let mut targets: Vec<(String, String)> = Vec::new();
        let mut missed: Vec<String> = Vec::new();
        if everyone || post.to.iter().any(|n| n == LEAD) {
            targets.push((LEAD.to_owned(), root.to_owned()));
        }
        for t in team
            .iter()
            .filter(|t| matches!(t.status.as_str(), "running" | "waiting"))
        {
            let name = norm(&task_name(t));
            if everyone || post.to.contains(&name) {
                targets.push((name, t.session_id.clone()));
            }
        }
        for n in post.to.iter().filter(|n| *n != ALL && *n != LEAD) {
            if !targets.iter().any(|(name, _)| name == n) {
                missed.push(n.clone());
            }
        }
        let body = render(post);
        let mut told = Vec::new();
        for (name, sid) in targets.into_iter().filter(|(_, s)| s != sender) {
            let job = Job {
                steer: true,
                synthetic: Some(Synthetic {
                    description: Some(format!("board: {} → {name}", post.from)),
                    metadata: Some(json!({ "source": "board", "seq": post.seq })),
                }),
                ..Job::default()
            };
            let rid = format!("board:{}:{}", post.seq, id("to"));
            let delivered = if sid == root {
                self.enqueue(&sid, &rid, &body, job, false).await.is_ok()
            } else {
                self.inject_running(&sid, &rid, &body, job)
                    .await
                    .is_ok_and(|ok| ok)
            };
            if delivered {
                told.push(name);
            } else {
                missed.push(name);
            }
        }
        match (told.is_empty(), missed.is_empty()) {
            (true, true) => "Nobody was woken; teammates see it on read.".into(),
            (false, true) => format!("Delivered to {}.", told.join(", ")),
            (true, false) => format!(
                "Not delivered to {} (finished or unknown).",
                missed.join(", ")
            ),
            (false, false) => format!(
                "Delivered to {}; not to {} (finished or unknown).",
                told.join(", "),
                missed.join(", ")
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_post_renders_with_its_sender_addressees_and_channel() {
        let p = Post {
            seq: 3,
            from: "scout".into(),
            to: vec!["lead".into()],
            channel: "api".into(),
            text: "found it".into(),
            at: 0,
        };
        assert_eq!(
            render(&p),
            r##"<board-post n="3" from="scout" to="lead" channel="#api">found it</board-post>"##
        );
    }

    #[test]
    fn names_are_matched_without_case_or_at_sign() {
        assert_eq!(norm(" @Scout "), "scout");
    }

    #[test]
    fn long_posts_are_clipped() {
        let s = "x".repeat(TEXT_CAP + 10);
        assert!(clip(&s).ends_with("(clipped)"));
        assert!(clip("short") == "short");
    }

    #[tokio::test]
    async fn concurrent_board_posts_get_distinct_monotonic_seqs()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let k = Kernel::open(
            dir.path(),
            crate::Config::new(Vec::new(), dir.path().join("cred")),
        )?;
        let sid = k
            .create(crate::NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let mut handles = Vec::new();
        for i in 0..8 {
            let k = k.clone();
            let sid = sid.clone();
            handles.push(tokio::spawn(async move {
                k.board_tool(
                    &sid,
                    json!({ "action": "post", "text": format!("msg {i}") }),
                )
                .await
            }));
        }
        for h in handles {
            h.await??;
        }
        let log = k
            .reader()
            .await?
            .aggregate_of(&sid, &[kind::BOARD_POSTED])?;
        let seqs: Vec<u64> = posts(&log).into_iter().map(|p| p.seq).collect();
        assert_eq!(seqs, (1..=8).collect::<Vec<_>>());
        k.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    async fn deliver_to_finished_teammate_does_not_spawn_a_new_turn()
    -> Result<(), Box<dyn std::error::Error>> {
        use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};

        let dir = tempfile::tempdir()?;
        let provider = Provider {
            name: "fake".into(),
            wire: Wire::OpenaiChat,
            base_url: "http://127.0.0.1:9/v1".into(),
            auth: Auth::None,
            headers: Vec::new(),
            models: vec![Model {
                id: "m1".into(),
                ..Model::default()
            }],
            reasoning: Reasoning::default(),
        };
        let mut cfg = crate::Config::new(vec![provider], dir.path().join("cred"));
        cfg.model = Some("fake/m1".into());
        let k = Kernel::open(dir.path(), cfg)?;
        let root = k
            .create(crate::NewSession {
                directory: dir.path().display().to_string(),
                ..Default::default()
            })
            .await?;
        let child = k
            .create(crate::NewSession {
                directory: dir.path().display().to_string(),
                parent_id: Some(root.clone()),
                ..Default::default()
            })
            .await?;
        let at = now();
        let stale_team = vec![Task {
            id: "task_scout".into(),
            parent_id: root.clone(),
            session_id: child.clone(),
            agent: None,
            slug: Some("scout".into()),
            kind: "agent".into(),
            title: "scout".into(),
            prompt: "scout".into(),
            model: None,
            background: true,
            status: "running".into(),
            attempt: 1,
            result: None,
            error: None,
            log: None,
            call_id: None,
            worktree: None,
            created: at,
            updated: at,
            started: Some(at),
            completed: None,
        }];
        let post = Post {
            seq: 1,
            from: LEAD.into(),
            to: vec!["scout".into()],
            channel: "general".into(),
            text: "ping".into(),
            at,
        };
        // Child has no active run in k.runs(): deliver must NOT spawn a turn.
        let report = k.deliver(&root, &root, &stale_team, &post).await;
        assert!(report.contains("Not delivered to scout"), "{report}");
        assert!(!k.running(&child));
        assert!(
            k.reader()
                .await?
                .aggregate_of(&child, &[kind::PROMPT_QUEUED])?
                .is_empty()
        );
        k.shutdown().await;
        Ok(())
    }
}
