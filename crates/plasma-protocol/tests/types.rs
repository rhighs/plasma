//! Fixture decoding for every wire type the TUI reads.

use plasma_protocol::types::*;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

type Test = Result<(), Box<dyn Error>>;

fn fixture(name: &str) -> Result<String, Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("types")
        .join(name);
    Ok(fs::read_to_string(path)?)
}

fn decode<T: serde::de::DeserializeOwned>(name: &str) -> Result<T, Box<dyn Error>> {
    Ok(serde_json::from_str(&fixture(name)?)?)
}

#[test]
fn server_info_decodes() -> Test {
    let info: ServerInfo = decode("server-info.json")?;
    assert_eq!(info.version, "0.2.0");
    assert_eq!(info.pid, 4211);
    assert_eq!(info.urls, ["http://127.0.0.1:4096"]);
    assert_eq!(info.paths.tmp, "/tmp/plasma");
    Ok(())
}

#[test]
fn config_documents_and_directories_decode() -> Test {
    let entries: Vec<ConfigEntry> = decode("config.json")?;
    assert_eq!(entries.len(), 2);
    match &entries[0] {
        ConfigEntry::Directory { path } => assert_eq!(path, "/tmp/app/.plasma"),
        ConfigEntry::Document { .. } => return Err("expected a directory entry".into()),
    }
    match &entries[1] {
        ConfigEntry::Document { path, info } => {
            assert_eq!(
                path.as_deref(),
                Some("/home/operator/.config/plasma/plasma.json")
            );
            assert_eq!(info.default_agent.as_deref(), Some("build"));
            assert_eq!(info.username.as_deref(), Some("operator"));
            assert_eq!(info.snapshots, Some(true));
            let Some(ModelSelector::Slug(slug)) = &info.model else {
                return Err("expected a slug model selector".into());
            };
            assert_eq!(slug, "anthropic/claude-sonnet-4-6");
            let Some(rules) = &info.permissions else {
                return Err("expected permissions".into());
            };
            assert_eq!(rules[0].effect, PermissionEffect::Ask);
        }
        ConfigEntry::Directory { .. } => return Err("expected a document entry".into()),
    }
    Ok(())
}

#[test]
fn location_decodes() -> Test {
    let location: LocationInfo = decode("location.json")?;
    assert_eq!(location.directory, "/tmp/app");
    assert_eq!(location.project.canonical, "/tmp/app");
    Ok(())
}

#[test]
fn session_info_decodes() -> Test {
    let session: DataEnvelope<SessionInfo> = decode("session.json")?;
    let session = session.data;
    assert_eq!(session.id, "ses_1");
    assert_eq!(session.parent_id.as_deref(), Some("ses_0"));
    assert_eq!(session.project_id, "prj_1");
    assert_eq!(session.outcome, Some(SessionOutcome::Succeeded));
    assert_eq!(session.tokens.cache.read, 100.0);
    assert_eq!(session.location.directory, "/tmp/app");
    Ok(())
}

#[test]
fn every_session_message_variant_decodes() -> Test {
    let page: MessagePage = decode("messages.json")?;
    let kinds: Vec<&str> = page
        .data
        .iter()
        .map(|message| match message {
            SessionMessage::User(_) => "user",
            SessionMessage::Assistant(_) => "assistant",
            SessionMessage::System(_) => "system",
            SessionMessage::Synthetic(_) => "synthetic",
            SessionMessage::Skill(_) => "skill",
            SessionMessage::Shell(_) => "shell",
            SessionMessage::AgentSwitched(_) => "agent-switched",
            SessionMessage::ModelSwitched(_) => "model-switched",
            SessionMessage::LocationSwitched(_) => "location-switched",
            SessionMessage::Compaction(_) => "compaction",
            SessionMessage::Idle(_) => "idle",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "user",
            "assistant",
            "system",
            "synthetic",
            "skill",
            "shell",
            "agent-switched",
            "model-switched",
            "location-switched",
            "compaction",
            "compaction",
            "compaction",
            "idle",
        ]
    );
    assert_eq!(page.cursor.next.as_deref(), Some("cursor_2"));
    assert_eq!(page.cursor.previous, None);

    let SessionMessage::Assistant(assistant) = &page.data[1] else {
        return Err("expected an assistant message".into());
    };
    assert_eq!(assistant.finish, Some(FinishReason::ToolCalls));
    assert_eq!(assistant.content.len(), 6);
    assert!(matches!(
        &assistant.content[0],
        AssistantPart::Reasoning { .. }
    ));
    assert!(matches!(&assistant.content[1], AssistantPart::Text { .. }));
    let states: Vec<&str> = assistant
        .content
        .iter()
        .filter_map(|part| match part {
            AssistantPart::Tool { state, .. } => Some(match state {
                ToolState::Streaming { .. } => "streaming",
                ToolState::Running { .. } => "running",
                ToolState::Completed { .. } => "completed",
                ToolState::Error { .. } => "error",
            }),
            AssistantPart::Text { .. } | AssistantPart::Reasoning { .. } => None,
        })
        .collect();
    assert_eq!(states, ["streaming", "running", "completed", "error"]);

    let compactions: Vec<CompactionState> = page
        .data
        .iter()
        .filter_map(|message| match message {
            SessionMessage::Compaction(compaction) => Some(compaction.status),
            _ => None,
        })
        .collect();
    assert_eq!(
        compactions,
        [
            CompactionState::Running,
            CompactionState::Completed,
            CompactionState::Failed
        ]
    );
    Ok(())
}

#[test]
fn permissions_decode() -> Test {
    let list: LocationList<PermissionRequest> = decode("permissions.json")?;
    assert_eq!(list.location.directory, "/tmp/app");
    let request = &list.data[0];
    assert_eq!(request.session_id, "ses_1");
    assert_eq!(request.resources, ["cargo test", "cargo build"]);
    assert_eq!(request.save, ["bash:*"]);
    Ok(())
}

#[test]
fn forms_decode_every_field_kind() -> Test {
    let list: DataEnvelope<Vec<FormInfo>> = decode("forms.json")?;
    let form = &list.data[0];
    assert_eq!(form.title, "Choose a branch");
    let keys: Vec<&str> = form.fields.iter().map(FormField::key).collect();
    assert_eq!(
        keys,
        ["branch", "count", "retries", "confirm", "labels", "auth"]
    );
    let FormField::String {
        options, custom, ..
    } = &form.fields[0]
    else {
        return Err("expected a string field".into());
    };
    assert_eq!(options[0].label, "main");
    assert_eq!(*custom, Some(true));
    let FormField::Integer { minimum, .. } = &form.fields[2] else {
        return Err("expected an integer field".into());
    };
    assert_eq!(
        minimum,
        &Some(FormNumber::Unbounded("Infinity".to_string()))
    );
    let FormField::Multiselect { default, .. } = &form.fields[4] else {
        return Err("expected a multiselect field".into());
    };
    assert_eq!(default, &["ui"]);
    Ok(())
}

#[test]
fn commands_models_and_agents_decode() -> Test {
    let commands: LocationList<CommandInfo> = decode("commands.json")?;
    assert_eq!(commands.data[0].name, "init");
    assert_eq!(commands.data[1].description, None);

    let models: LocationList<ModelInfo> = decode("models.json")?;
    let model = &models.data[0];
    assert_eq!(model.model_id, "claude-sonnet-4-6");
    assert_eq!(model.status, ModelStatus::Active);
    assert_eq!(model.limit.context, 200_000);
    assert_eq!(model.variants[0].id, "thinking");
    assert_eq!(model.cost[0].cache.write, 3.75);

    let agents: LocationList<AgentInfo> = decode("agents.json")?;
    assert_eq!(agents.data[0].mode, AgentMode::Primary);
    assert_eq!(agents.data[1].mode, AgentMode::Subagent);
    assert!(agents.data[1].hidden);
    Ok(())
}

#[test]
fn tasks_decode() -> Test {
    let tasks: DataEnvelope<Vec<TaskInfo>> = decode("tasks.json")?;
    assert_eq!(tasks.data[0].status, TaskStatus::Running);
    assert_eq!(
        tasks.data[0]
            .workflow
            .as_ref()
            .map(|workflow| workflow.run_id.as_str()),
        Some("wfr_1")
    );
    assert_eq!(tasks.data[0].isolation, Some(TaskIsolation::Worktree));
    assert_eq!(tasks.data[1].status, TaskStatus::TimedOut);
    assert_eq!(tasks.data[1].dependencies, ["tsk_1"]);
    // R19 parity fields: usage is joined, attempt and stall are derived.
    let usage = tasks.data[0]
        .usage
        .as_ref()
        .ok_or("expected joined usage")?;
    assert_eq!(usage.cost, 0.42);
    assert_eq!(usage.tokens.input, 120.0);
    assert_eq!(tasks.data[0].attempt, Some(2));
    assert_eq!(tasks.data[0].stalled, Some(true));
    assert_eq!(tasks.data[0].waiting_until, Some(1760000100000.0));
    assert!(tasks.data[1].usage.is_none());
    Ok(())
}

#[test]
fn workflows_decode() -> Test {
    let runs: DataEnvelope<Vec<WorkflowRun>> = decode("workflows.json")?;
    assert_eq!(runs.data[0].status, WorkflowStatus::Running);
    assert_eq!(runs.data[0].source, WorkflowSource::Project);
    assert_eq!(runs.data[0].current_step.as_deref(), Some("step_2"));
    assert_eq!(runs.data[0].waiting_until, Some(1760000120000.0));
    let projection = runs.data[0].projection.ok_or("expected a projection")?;
    assert_eq!(projection.agents, 8);
    assert_eq!(projection.projected_tokens, 4200);

    let detail: WorkflowDetail = decode("workflow-detail.json")?;
    assert_eq!(detail.steps.len(), 2);
    assert_eq!(detail.steps[0].kind, WorkflowStepKind::Phase);
    assert_eq!(detail.steps[1].state, WorkflowStepState::Failed);
    assert_eq!(detail.steps[1].attempt, 2.0);
    assert_eq!(detail.steps[1].task_id.as_deref(), Some("tsk_1"));
    Ok(())
}

#[test]
fn workflow_definitions_decode_with_declared_phases() -> Test {
    let definitions: DataEnvelope<Vec<WorkflowDefinition>> = decode("workflow-definitions.json")?;
    assert_eq!(definitions.data.len(), 2);
    assert_eq!(definitions.data[0].name, "review");
    assert_eq!(definitions.data[0].phases.len(), 3);
    assert_eq!(definitions.data[0].phases[0].title, "Plan");
    assert_eq!(
        definitions.data[0].phases[0].detail.as_deref(),
        Some("Split the change into areas")
    );
    assert_eq!(
        definitions.data[0].path.as_deref(),
        Some(".plasma/workflows/review.ts")
    );
    assert_eq!(definitions.data[1].source, WorkflowSource::Builtin);
    assert!(definitions.data[1].phases.is_empty());
    Ok(())
}

#[test]
fn vcs_status_decodes() -> Test {
    let status: LocationList<VcsFileStatus> = decode("vcs.json")?;
    assert_eq!(status.data.len(), 3);
    assert_eq!(status.data[0].status, VcsFileState::Modified);
    assert_eq!(status.data[1].status, VcsFileState::Added);
    assert_eq!(status.data[2].status, VcsFileState::Deleted);
    Ok(())
}

#[test]
fn event_envelope_decodes_and_dispatches_data() -> Test {
    let event: Event = serde_json::from_str(
        r#"{"id":"evt_1","type":"server.connected","created":1.0,"data":{},"durable":{"aggregateID":"ses_1","seq":2,"version":1}}"#,
    )?;
    assert_eq!(event.event_type, "server.connected");
    assert_eq!(event.durable.as_ref().map(|durable| durable.seq), Some(2));

    let payload: serde_json::Value = event.decode_data()?;
    assert_eq!(payload, serde_json::json!({}));
    // The server's live `server.connected` frame has no `created` field; the
    // stream must not treat that as a malformed event.
    let connected: Event =
        serde_json::from_str(r#"{"id":"evt_2","type":"server.connected","data":{}}"#)?;
    assert_eq!(connected.created, 0.0);
    Ok(())
}
