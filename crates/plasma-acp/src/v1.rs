use std::collections::{HashMap, HashSet};

use agent_client_protocol_schema::{ProtocolVersion, v1, v2};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub(crate) struct Translator {
    notices: bool,
    compaction: bool,
    sessions: HashMap<String, HashSet<String>>,
}

impl Translator {
    pub(crate) fn new(client: &v1::ClientCapabilities) -> Self {
        let session = client.session.as_ref();
        Self {
            notices: session.is_some_and(|s| s.notices.is_some()),
            compaction: session.is_some_and(|s| s.compaction.is_some()),
            sessions: HashMap::new(),
        }
    }

    pub(crate) fn open_session(&mut self, sid: &str) {
        self.sessions.insert(sid.to_owned(), HashSet::new());
    }

    pub(crate) fn translate(
        &mut self,
        sid: &str,
        update: v2::SessionUpdate,
    ) -> Vec<v1::SessionUpdate> {
        use v2::SessionUpdate as Update;

        let Some(calls) = self.sessions.get_mut(sid) else {
            return Vec::new();
        };
        match update {
            Update::UserMessage(m) => chunks(
                m.content.take(),
                &m.message_id,
                v1::SessionUpdate::UserMessageChunk,
            ),
            Update::AgentMessage(m) => chunks(
                m.content.take(),
                &m.message_id,
                v1::SessionUpdate::AgentMessageChunk,
            ),
            Update::AgentThought(m) => chunks(
                m.content.take(),
                &m.message_id,
                v1::SessionUpdate::AgentThoughtChunk,
            ),
            Update::ToolCallUpdate(call) => tool_call(calls, call).into_iter().collect(),
            Update::PlanUpdate(plan) => plan_entries(plan)
                .map(|entries| v1::SessionUpdate::Plan(v1::Plan::new(entries)))
                .into_iter()
                .collect(),
            Update::PlanRemoved(_) => vec![v1::SessionUpdate::Plan(v1::Plan::new(Vec::new()))],
            Update::ConfigOptionUpdate(u) => vec![v1::SessionUpdate::ConfigOptionUpdate(
                v1::ConfigOptionUpdate::new(config_options(&u.config_options)),
            )],
            Update::Notice(_) if !self.notices => Vec::new(),
            Update::CompactionUpdate(_) if !self.compaction => Vec::new(),
            Update::AgentMessageChunk(_)
            | Update::AgentThoughtChunk(_)
            | Update::AvailableCommandsUpdate(_)
            | Update::SessionInfoUpdate(_)
            | Update::UsageUpdate(_)
            | Update::Notice(_)
            | Update::CompactionUpdate(_) => recast(&update).into_iter().collect(),
            _ => Vec::new(),
        }
    }
}

pub(crate) fn initialize_response(version: &str) -> v1::InitializeResponse {
    v1::InitializeResponse::new(ProtocolVersion::V1)
        .agent_capabilities(
            v1::AgentCapabilities::new()
                .load_session(true)
                .prompt_capabilities(
                    v1::PromptCapabilities::new()
                        .image(true)
                        .embedded_context(true),
                )
                .session_capabilities(
                    v1::SessionCapabilities::new()
                        .list(v1::SessionListCapabilities::new())
                        .close(v1::SessionCloseCapabilities::new())
                        .delete(v1::SessionDeleteCapabilities::new()),
                ),
        )
        .agent_info(v1::Implementation::new("plasma", version).title("Plasma"))
}

pub(crate) fn prompt_response(stop: v2::StopReason) -> Result<v1::PromptResponse, v2::Error> {
    let reason = match stop {
        v2::StopReason::MaxTokens => v1::StopReason::MaxTokens,
        v2::StopReason::MaxTurnRequests => v1::StopReason::MaxTurnRequests,
        v2::StopReason::Refusal => v1::StopReason::Refusal,
        v2::StopReason::Cancelled => v1::StopReason::Cancelled,
        v2::StopReason::Error(e) => {
            return Err(e.error.map_or_else(v2::Error::internal_error, |e| *e));
        }
        _ => v1::StopReason::EndTurn,
    };
    Ok(v1::PromptResponse::new(reason))
}

pub(crate) fn config_options(opts: &[v2::SessionConfigOption]) -> Vec<v1::SessionConfigOption> {
    opts.iter()
        .filter_map(|opt| {
            let mut val = serde_json::to_value(opt).ok()?;
            rename(&mut val, "configId", "id");
            for group in val
                .get_mut("options")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                rename(group, "groupId", "group");
            }
            serde_json::from_value(val).ok()
        })
        .collect()
}

fn rename(val: &mut Value, from: &str, to: &str) {
    if let Some(obj) = val.as_object_mut()
        && let Some(v) = obj.remove(from)
    {
        obj.insert(to.to_owned(), v);
    }
}

fn recast<T: DeserializeOwned>(val: &impl Serialize) -> Option<T> {
    serde_json::from_value(serde_json::to_value(val).ok()?).ok()
}

fn chunks(
    blocks: Option<Vec<v2::ContentBlock>>,
    id: &v2::MessageId,
    wrap: fn(v1::ContentChunk) -> v1::SessionUpdate,
) -> Vec<v1::SessionUpdate> {
    blocks
        .iter()
        .flatten()
        .filter_map(recast)
        .map(|block| wrap(v1::ContentChunk::new(block).message_id(id.0.as_ref())))
        .collect()
}

fn plan_entries(plan: v2::PlanUpdate) -> Option<Vec<v1::PlanEntry>> {
    let v2::PlanUpdateContent::Items(items) = plan.plan else {
        return None;
    };
    Some(
        items
            .entries
            .into_iter()
            .filter_map(|mut entry| {
                if entry.status == v2::PlanEntryStatus::Cancelled {
                    entry.status = v2::PlanEntryStatus::Completed;
                }
                recast(&entry)
            })
            .collect(),
    )
}

fn tool_call(calls: &mut HashSet<String>, call: v2::ToolCallUpdate) -> Option<v1::SessionUpdate> {
    let fields = v1::ToolCallUpdateFields::new()
        .content(tool_content(&call))
        .name(call.name.take())
        .title(call.title.take())
        .kind(call.kind.value().and_then(recast::<v1::ToolKind>))
        .status(call.status.value().map(|status| match status {
            v2::ToolCallStatus::Pending => v1::ToolCallStatus::Pending,
            v2::ToolCallStatus::Completed => v1::ToolCallStatus::Completed,
            v2::ToolCallStatus::Failed | v2::ToolCallStatus::Cancelled => {
                v1::ToolCallStatus::Failed
            }
            _ => v1::ToolCallStatus::InProgress,
        }))
        .locations(
            call.locations
                .value()
                .map(|locs| locs.iter().filter_map(recast).collect::<Vec<_>>()),
        )
        .raw_input(call.raw_input.take())
        .raw_output(call.raw_output.take());
    if fields == v1::ToolCallUpdateFields::new() {
        return None;
    }
    let id = call.tool_call_id.0;
    if !calls.insert(id.to_string()) {
        return Some(v1::SessionUpdate::ToolCallUpdate(v1::ToolCallUpdate::new(
            id, fields,
        )));
    }
    let mut first = v1::ToolCall::new(id, "");
    first.update(fields);
    Some(v1::SessionUpdate::ToolCall(first))
}

fn tool_content(call: &v2::ToolCallUpdate) -> Option<Vec<v1::ToolCallContent>> {
    let content: Vec<v1::ToolCallContent> = call
        .content
        .value()?
        .iter()
        .flat_map(|item| match item {
            v2::ToolCallContent::Content(c) => recast::<v1::ContentBlock>(&c.content)
                .map(v1::ToolCallContent::from)
                .into_iter()
                .collect(),
            v2::ToolCallContent::Diff(diff) => diffs(diff),
            v2::ToolCallContent::Terminal(_) => call
                .raw_output
                .value()
                .and_then(|out| out["output"].as_str())
                .filter(|text| !text.is_empty())
                .map(v1::ToolCallContent::from)
                .into_iter()
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    (!content.is_empty()).then_some(content)
}

fn diffs(diff: &v2::Diff) -> Vec<v1::ToolCallContent> {
    let (path, added) = match diff.changes.first().map(|c| &c.operation) {
        Some(v2::DiffChangeOperation::Add(p)) => (&p.path.0, true),
        Some(v2::DiffChangeOperation::Modify(p)) => (&p.path.0, false),
        _ => return Vec::new(),
    };
    diff.patch
        .iter()
        .flat_map(|patch| hunks(&patch.text))
        .map(|(old, new)| {
            v1::Diff::new(path.clone(), new)
                .old_text((!added).then_some(old))
                .into()
        })
        .collect()
}

fn hunks(patch: &str) -> Vec<(String, String)> {
    let mut hunks: Vec<(String, String)> = Vec::new();
    let mut last = "";
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@ ") {
            hunks.push((String::new(), String::new()));
            continue;
        }
        let Some((old, new)) = hunks.last_mut() else {
            continue;
        };
        let Some((mark, text)) = line.split_at_checked(1) else {
            continue;
        };
        if mark == "\\" {
            if last != "+" {
                old.pop();
            }
            if last != "-" {
                new.pop();
            }
        }
        if matches!(mark, " " | "-") {
            old.push_str(text);
        }
        if matches!(mark, " " | "+") {
            new.push_str(text);
        }
        last = mark;
    }
    hunks
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;

    #[test]
    fn a_patch_becomes_one_diff_per_hunk() {
        let patch = "diff --git /w/a.txt /w/a.txt\n--- /w/a.txt\n+++ /w/a.txt\n\
            @@ -1,2 +1,2 @@\n keep\n--- old\n+++ new\n\
            @@ -9,1 +9,1 @@\n-tail\n\\ No newline at end of file\n+end\n";
        let change = |op: fn(&'static str) -> v2::DiffChange| {
            diffs(&v2::Diff::patch(patch, vec![op("/w/a.txt")]))
        };

        assert_eq!(
            change(v2::DiffChange::modify),
            vec![
                v1::Diff::new(Path::new("/w/a.txt"), "keep\n++ new\n")
                    .old_text("keep\n-- old\n")
                    .into(),
                v1::Diff::new(Path::new("/w/a.txt"), "end\n")
                    .old_text("tail")
                    .into(),
            ]
        );
        assert!(change(v2::DiffChange::add).iter().all(|item| matches!(
            item,
            v1::ToolCallContent::Diff(diff) if diff.old_text.is_none()
        )));
    }

    #[test]
    fn a_stop_reason_becomes_a_response_or_an_error() {
        let reason = |stop| prompt_response(stop).map(|r| r.stop_reason);
        assert_eq!(reason(v2::StopReason::EndTurn), Ok(v1::StopReason::EndTurn));
        assert_eq!(
            reason(v2::StopReason::MaxTokens),
            Ok(v1::StopReason::MaxTokens)
        );
        assert_eq!(reason(v2::StopReason::Refusal), Ok(v1::StopReason::Refusal));
        assert_eq!(
            reason(v2::StopReason::Cancelled),
            Ok(v1::StopReason::Cancelled)
        );
        let failure = v2::Error::internal_error().data("provider down");
        assert_eq!(
            reason(v2::StopReason::Error(
                v2::ErrorStopReason::new().error(failure.clone())
            )),
            Err(failure)
        );
    }

    #[test]
    fn updates_follow_the_client_capabilities_and_known_sessions() {
        let notice =
            || v2::SessionUpdate::Notice(v2::Notice::new(v2::NoticeSeverity::Info, "Heads up"));
        let compaction = || {
            v2::SessionUpdate::CompactionUpdate(
                v2::CompactionUpdate::new("c1").status(v2::CompactionStatus::Completed),
            )
        };
        let count = |caps: Value, sid: &str| {
            let caps: v1::ClientCapabilities = serde_json::from_value(caps).unwrap();
            let mut translator = Translator::new(&caps);
            translator.open_session("s1");
            translator.translate(sid, notice()).len()
                + translator.translate(sid, compaction()).len()
        };
        let all = json!({ "session": { "notices": {}, "compaction": {} } });
        assert_eq!(count(all.clone(), "s1"), 2);
        assert_eq!(count(all, "child"), 0);
        assert_eq!(count(json!({}), "s1"), 0);
    }

    #[test]
    fn cancelled_work_and_plans_use_v1_states() {
        let mut translator = Translator::new(&v1::ClientCapabilities::new());
        translator.open_session("s1");
        let call = v2::ToolCallUpdate::new("c1")
            .title("Run tests")
            .status(v2::ToolCallStatus::Cancelled);
        assert!(matches!(
            &translator.translate("s1", v2::SessionUpdate::ToolCallUpdate(call))[..],
            [v1::SessionUpdate::ToolCall(c)] if c.status == v1::ToolCallStatus::Failed
        ));

        let entry = v2::PlanEntry::new(
            "Skip it",
            v2::PlanEntryPriority::Medium,
            v2::PlanEntryStatus::Cancelled,
        );
        let plan = v2::PlanUpdate::new(v2::PlanUpdateContent::items("default", vec![entry]));
        assert!(matches!(
            &translator.translate("s1", v2::SessionUpdate::PlanUpdate(plan))[..],
            [v1::SessionUpdate::Plan(p)]
                if p.entries.len() == 1 && p.entries[0].status == v1::PlanEntryStatus::Completed
        ));
        let removed = v2::SessionUpdate::PlanRemoved(v2::PlanRemoved::new("default"));
        assert!(matches!(
            &translator.translate("s1", removed)[..],
            [v1::SessionUpdate::Plan(p)] if p.entries.is_empty()
        ));
    }
}
