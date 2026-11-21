//! The slash-command manifest: parsing, the effect each command emits, the
//! help sheet and the generated cheatsheet section.

mod common;

use common::{Test, load_messages, model, ready, session_info, submitted};
use plasma_protocol::{AgentInfo, ModelRef, SessionInfo};
use plasma_tui_core::{
    AppState, BlockKind, COMMANDS, Effect, Msg, Overlay, RowKind, Unsupported, help_rows, update,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn notices(state: &AppState) -> Vec<String> {
    state
        .blocks()
        .into_iter()
        .filter_map(|block| match &block.kind {
            BlockKind::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .chain(state.notice.iter().map(|notice| notice.text.clone()))
        .collect()
}

/// A state whose server answers every operation, to reach the flows the
/// unsupported list hides.
fn full() -> AppState {
    let mut state = ready();
    state.unsupported = Unsupported(&[]);
    state
}

fn last_notice(state: &AppState) -> String {
    notices(state).pop().unwrap_or_default()
}

fn with_metadata(
    id: &str,
    parent: Option<&str>,
    metadata: Value,
) -> Result<SessionInfo, Box<dyn std::error::Error>> {
    let mut info = serde_json::to_value(json!({
        "id": id,
        "parentID": parent,
        "projectID": "proj_1",
        "agent": "build",
        "model": { "id": "m", "providerID": "p" },
        "cost": 0.0,
        "tokens": { "input": 0.0, "output": 0.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
        "time": { "created": 1.0, "updated": 1.0 },
        "location": { "directory": "/tmp/app" }
    }))?;
    info["metadata"] = metadata;
    Ok(serde_json::from_value(info)?)
}

fn agent(id: &str, mode: &str, hidden: bool) -> Result<AgentInfo, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "name": id,
        "mode": mode,
        "hidden": hidden,
        "permissions": []
    }))?)
}

#[test]
fn every_name_is_unique() {
    let mut seen = BTreeSet::new();
    for spec in COMMANDS {
        let name = spec.name;
        assert!(seen.insert(name), "/{name} is listed twice");
        assert_eq!(plasma_tui_core::commands::find(name), Some(spec));
    }
}

#[test]
fn compatibility_commands_run_but_stay_out_of_discovery() {
    let hidden: Vec<&str> = COMMANDS
        .iter()
        .filter(|spec| spec.hidden)
        .map(|spec| spec.name)
        .collect();
    assert_eq!(hidden, ["theme", "mode"]);

    let mut state = ready();
    // `/theme` with no argument opens the tiers, and with one writes the setting.
    assert!(submitted(&mut state, "/theme").is_empty());
    assert_eq!(state.overlays.top(), Some(Overlay::Themes));
    update(&mut state, Msg::PopOverlay);
    let mut expected = state.settings.clone();
    expected.theme = Some("256".to_string());
    assert_eq!(
        submitted(&mut state, "/theme 256"),
        [Effect::PersistSettings(expected)]
    );
    // `/mode` is the same switch `/settings` row 0 makes.
    assert_eq!(
        submitted(&mut state, "/mode inline"),
        [Effect::SetScreen {
            mode: Some(plasma_tui_core::ScreenMode::Inline),
        }]
    );
    assert_eq!(
        submitted(&mut state, "/mode fullscreen"),
        [Effect::SetScreen {
            mode: Some(plasma_tui_core::ScreenMode::Fullscreen),
        }]
    );
    // A bad argument warns instead of switching.
    assert!(submitted(&mut state, "/mode sideways").is_empty());
    assert!(
        notices(&state)
            .last()
            .is_some_and(|text| text.contains("/mode takes fullscreen or inline"))
    );

    let rows = help_rows(&state);
    let palette = plasma_tui_core::overlay::command_rows(&state);
    for spec in COMMANDS.iter().filter(|spec| spec.hidden) {
        assert!(
            !rows
                .iter()
                .any(|row| row.kind == RowKind::Command && row.id == spec.name),
            "/{} is off the help sheet",
            spec.name
        );
        assert!(
            !palette.iter().any(|row| row.id == spec.name),
            "/{} is off the palette",
            spec.name
        );
        // Typing the exact name is still enough to complete it.
        assert!(
            plasma_tui_core::commands::completed(spec.name).any(|known| known.name == spec.name),
            "/{} is still known",
            spec.name
        );
    }
    // Typed compatibility and the dynamic surfaces keep their own commands.
    for name in ["theme", "mode", "settings", "workflows", "approvals"] {
        assert!(
            plasma_tui_core::commands::find(name).is_some(),
            "/{name} still resolves"
        );
    }
    for name in ["workflows", "approvals"] {
        assert!(
            palette.iter().any(|row| row.id == name),
            "/{name} is still on the palette"
        );
    }
}

#[test]
fn help_and_the_palette_list_each_command_once() -> Test {
    let mut state = full();
    let server: Vec<plasma_protocol::CommandInfo> =
        ["deploy", "login", "review", "theme", "connect"]
            .into_iter()
            .map(|name| serde_json::from_value(json!({ "name": name, "description": "server" })))
            .collect::<Result<_, _>>()?;
    update(&mut state, Msg::CommandsLoaded(server));

    let help: Vec<String> = help_rows(&state)
        .into_iter()
        .filter(|row| row.kind == RowKind::Command)
        .map(|row| row.id)
        .collect();
    let palette: Vec<String> = plasma_tui_core::overlay::command_rows(&state)
        .into_iter()
        .map(|row| row.id)
        .collect();
    let mut expected: Vec<&str> = plasma_tui_core::commands::discoverable()
        .map(|spec| spec.name)
        .collect();
    expected.push("deploy");
    expected.sort_unstable();
    for (surface, mut ids) in [("help", help), ("the palette", palette)] {
        ids.sort_unstable();
        assert_eq!(ids, expected, "{surface} lists each command once");
    }
    Ok(())
}

#[test]
fn latest_follows_retained_output_without_sending_a_prompt() {
    let mut state = ready();
    state.scroll.measure(100, 8);
    state.scroll.scroll(-20);
    assert!(!state.scroll.following());
    assert!(update(&mut state, Msg::FollowTranscript).is_empty());
    assert!(state.scroll.following());
    assert!(state.composer.draft().is_empty());
    assert!(state.overlays.is_empty());
}

#[test]
fn a_word_without_a_slash_stays_a_prompt() {
    let mut state = ready();
    let effects = submitted(&mut state, "new");
    assert!(
        matches!(effects.as_slice(), [Effect::AdmitPrompt { text, .. }] if text == "new"),
        "{effects:?}"
    );
    submitted(&mut state, "clear the cache please");
    assert!(notices(&state).is_empty());
}

#[test]
fn unknown_slash_names_and_absolute_paths_are_sent_as_prompts() {
    for text in [
        "/claer",
        "/sesions",
        "/tmp",
        "/usr/local/bin/plasma fix this",
        "/help/file",
    ] {
        let mut state = ready();
        state.composer.set_draft(text);
        assert!(!plasma_tui_core::slash::draft_is_command(&state));
        let effects = submitted(&mut state, text);
        assert!(
            matches!(effects.as_slice(), [Effect::AdmitPrompt { text: sent, .. }] if sent == text),
            "{effects:?}"
        );
        assert!(state.composer.draft().is_empty());
        assert!(notices(&state).is_empty());
    }
}

#[test]
fn folded_paste_is_classified_by_the_command_it_submits() {
    let mut state = full();
    let draft = format!("/help {}", "x".repeat(plasma_tui_core::PASTE_CHARS));
    state.composer.paste(&draft);
    assert_ne!(state.composer.draft(), draft);
    assert!(plasma_tui_core::slash::draft_is_command(&state));
    assert_eq!(
        update(&mut state, Msg::SubmitPrompt),
        [Effect::FetchCommands]
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Help));

    state.composer.set_draft("/help");
    state
        .composer
        .editor_mut()
        .set_mode(plasma_tui_core::Mode::Shell);
    assert!(!plasma_tui_core::slash::draft_is_command(&state));
}

#[test]
fn help_opens_the_grouped_sheet_generated_from_the_manifest() {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/help"),
        vec![Effect::FetchCommands],
        "the sheet lists the server's commands too"
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Help));

    let rows = help_rows(&state);
    let headers: Vec<&str> = rows
        .iter()
        .filter(|row| row.kind == RowKind::Header)
        .map(|row| row.title.as_str())
        .collect();
    assert_eq!(
        headers,
        vec![
            "app",
            "session",
            "conversation",
            "model and agent",
            "tools and integrations",
            "workflows",
            "keys"
        ]
    );
    for spec in plasma_tui_core::commands::discoverable() {
        assert!(
            rows.iter()
                .any(|row| row.kind == RowKind::Command && row.id == spec.name),
            "/{} is on the sheet",
            spec.name
        );
    }
    let sessions = rows
        .iter()
        .find(|row| row.id == "sessions")
        .and_then(|row| row.detail.clone())
        .unwrap_or_default();
    assert!(sessions.starts_with("ctrl+s · "), "{sessions}");
    assert!(!sessions.contains("(also "), "{sessions}");
    assert!(rows.iter().any(|row| {
        row.id == "key:session.interrupt"
            && row.title == "esc"
            && row.detail.as_deref()
                == Some("interrupt a running turn; popups and overlays close first")
    }));
    assert!(rows.iter().any(|row| {
        row.id == "key:ctrl+c"
            && row.title == "ctrl+c"
            && row.detail.as_deref() == Some("clear the draft")
    }));

    // Accepting a command row puts it in the draft.
    let index = rows.iter().position(|row| row.id == "goal").unwrap_or(0);
    update(
        &mut state,
        Msg::OverlayMove {
            delta: index as isize,
        },
    );
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "/goal ");
}

#[test]
fn new_leaves_the_session_and_the_next_prompt_carries_its_agent() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session_info("ses_1", None, "one", 1.0, 0.0)?)),
    );
    assert!(submitted(&mut state, "/new").is_empty());
    assert_eq!(state.active_session(), None);
    let effects = submitted(&mut state, "next task");
    assert_eq!(
        effects,
        vec![Effect::CreateSession {
            text: "next task".to_string(),
            agent: Some("build".to_string()),
            model: None,
        }]
    );
    Ok(())
}

#[test]
fn retired_commands_are_absent_and_old_login_never_submits() {
    for name in [
        "clear",
        "reset",
        "resume",
        "q",
        "status",
        "context",
        "fullscreen",
        "inline",
        "latest",
        "save-agent-global",
        "login",
    ] {
        assert!(plasma_tui_core::commands::find(name).is_none(), "/{name}");
    }
    let mut state = ready();
    assert!(submitted(&mut state, "/login openai secret-key").is_empty());
    assert!(state.composer.draft().is_empty());
    assert_eq!(last_notice(&state), "Use /connect instead of /login");
}

#[test]
fn models_opens_the_picker_or_switches_by_name() -> Test {
    let mut state = ready();
    assert_eq!(submitted(&mut state, "/models"), vec![Effect::FetchModels]);
    assert_eq!(state.overlays.top(), Some(Overlay::Models));
    update(&mut state, Msg::PopOverlay);
    update(
        &mut state,
        Msg::ModelsLoaded(vec![model("sonnet", "anthropic")?, model("gpt", "openai")?]),
    );
    let effects = submitted(&mut state, "/models openai/gpt");
    assert_eq!(
        effects,
        vec![Effect::SelectModel(plasma_protocol::ModelSelectionUpdate {
            session_id: Some("ses_1".into()),
            model: plasma_tui_core::parse_model_slug("openai/gpt"),
            effort: None,
        })]
    );
    assert!(submitted(&mut state, "/models nothing-like-it").is_empty());
    assert!(last_notice(&state).contains("no model matches"));
    Ok(())
}

#[test]
fn models_refreshes_a_loaded_catalog_and_accepts_an_unlisted_slug() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::ModelsLoaded(vec![model("gpt-6.1-sol", "varco")?]),
    );
    assert_eq!(submitted(&mut state, "/models"), vec![Effect::FetchModels]);
    update(&mut state, Msg::PopOverlay);
    assert_eq!(
        submitted(&mut state, "/models varco/gpt-6.2-sol"),
        vec![Effect::SelectModel(plasma_protocol::ModelSelectionUpdate {
            session_id: Some("ses_1".into()),
            model: plasma_tui_core::parse_model_slug("varco/gpt-6.2-sol"),
            effort: None,
        })]
    );
    assert_eq!(
        submitted(&mut state, "/models varco/gpt-6.2-sol#low"),
        vec![Effect::SelectModel(plasma_protocol::ModelSelectionUpdate {
            session_id: Some("ses_1".into()),
            model: plasma_tui_core::parse_model_slug("varco/gpt-6.2-sol#low"),
            effort: None,
        })]
    );
    Ok(())
}

#[test]
fn a_model_picked_before_a_session_exists_starts_the_next_session() -> Test {
    let mut state = AppState::default();
    update(&mut state, Msg::Tick { now: 1_000.0 });
    submitted(&mut state, "/models");
    update(
        &mut state,
        Msg::ModelsLoaded(vec![model("sonnet", "anthropic")?, model("gpt", "openai")?]),
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    let effects = update(&mut state, Msg::OverlayAccept);
    assert_eq!(
        effects,
        vec![Effect::SelectModel(plasma_protocol::ModelSelectionUpdate {
            session_id: None,
            model: plasma_tui_core::parse_model_slug("openai/gpt"),
            effort: None
        })]
    );
    assert_eq!(state.overlays.top(), None);
    Ok(())
}

#[test]
fn agents_switches_the_primary_agent() -> Test {
    let mut state = ready();
    assert_eq!(submitted(&mut state, "/agents"), vec![Effect::FetchAgents]);
    assert_eq!(state.overlays.top(), Some(Overlay::AgentPicker));
    update(
        &mut state,
        Msg::AgentsLoaded(vec![
            agent("build", "primary", false)?,
            agent("plan", "primary", false)?,
            agent("explore", "subagent", false)?,
        ]),
    );
    let surface = state.overlays.top_surface().ok_or("picker is open")?;
    let rows = plasma_tui_core::surface_rows(&state, surface);
    let ids: Vec<&str> = rows.items().iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, vec!["build", "plan"], "subagents are not primary");
    update(&mut state, Msg::OverlayMove { delta: 1 });
    let effects = update(&mut state, Msg::OverlayAccept);
    assert_eq!(
        effects,
        vec![Effect::SwitchAgent {
            session_id: "ses_1".to_string(),
            agent: "plan".to_string(),
        }]
    );
    Ok(())
}

#[test]
fn settings_change_and_persist_client_preferences() -> Test {
    let mut state = ready();
    assert_eq!(
        submitted(&mut state, "/settings"),
        [Effect::FetchSkillSettings]
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Settings));
    // Row 0 is the screen.
    let effects = update(&mut state, Msg::OverlayAccept);
    let mut expected = plasma_tui_core::Settings {
        screen: Some("inline".to_string()),
        ..Default::default()
    };
    assert_eq!(
        effects,
        vec![
            Effect::SetScreen {
                mode: Some(plasma_tui_core::ScreenMode::Inline)
            },
            Effect::PersistSettings(expected.clone()),
        ]
    );
    // Row 1 hides reasoning, for this session too.
    update(&mut state, Msg::OverlayMove { delta: 1 });
    let effects = update(&mut state, Msg::OverlayAccept);
    expected.thinking = Some(false);
    assert_eq!(effects, vec![Effect::PersistSettings(expected.clone())]);
    assert!(!state.overlays.reasoning_visible("ses_1"));
    // Row 2 cycles the theme.
    update(&mut state, Msg::OverlayMove { delta: 1 });
    let effects = update(&mut state, Msg::OverlayAccept);
    expected.theme = Some("truecolor".to_string());
    assert_eq!(effects, vec![Effect::PersistSettings(expected)]);
    Ok(())
}

#[test]
fn goal_sets_shows_pauses_resumes_and_clears() -> Test {
    let mut state = full();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(with_metadata(
            "ses_1",
            None,
            json!({ "pinned": true }),
        )?)),
    );
    assert!(submitted(&mut state, "/goal").is_empty());
    assert_eq!(state.overlays.top(), Some(Overlay::Goal));
    update(&mut state, Msg::PopOverlay);

    let effects = submitted(&mut state, "/goal ship the release");
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("goal set")
    );
    assert_eq!(
        effects,
        vec![Effect::UpdateSession {
            session_id: "ses_1".to_string(),
            title: None,
            metadata: Some(json!({
                "pinned": true,
                "goal": { "text": "ship the release", "status": "active" }
            })),
        }]
    );
    assert!(submitted(&mut state, "/goal status").is_empty());
    assert_eq!(state.overlays.top(), Some(Overlay::Goal));
    let surface = state.overlays.top_surface().ok_or("goal details")?;
    let plasma_tui_core::Rows::Items(rows) = plasma_tui_core::surface_rows(&state, surface) else {
        return Err("goal rows not ready".into());
    };
    assert!(
        rows.iter()
            .any(|row| row.title.contains("ship the release"))
    );
    update(&mut state, Msg::PopOverlay);

    let effects = submitted(&mut state, "/goal pause");
    assert!(matches!(
        effects.as_slice(),
        [Effect::UpdateSession { metadata: Some(metadata), .. }]
            if metadata["goal"]["status"] == "paused" && metadata["pinned"] == true
    ));

    let effects = submitted(&mut state, "/goal resume");
    assert!(matches!(
        effects.as_slice(),
        [Effect::UpdateSession { metadata: Some(metadata), .. }]
            if metadata["goal"]["status"] == "active"
    ));

    let effects = submitted(&mut state, "/goal clear");
    assert_eq!(
        effects,
        vec![Effect::UpdateSession {
            session_id: "ses_1".to_string(),
            title: None,
            metadata: Some(json!({ "pinned": true })),
        }]
    );
    Ok(())
}

#[test]
fn btw_asks_and_shows_the_answer_without_a_prompt() {
    let mut state = full();
    let effects = submitted(&mut state, "/btw what is the test command?");
    assert_eq!(
        effects,
        vec![Effect::Generate {
            session_id: "ses_1".to_string(),
            question: "what is the test command?".to_string(),
        }]
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Answer));
    assert_eq!(state.composer.outbox_len(), 0, "nothing joins the session");
    update(
        &mut state,
        Msg::BtwAnswered {
            question: "what is the test command?".to_string(),
            answer: Ok("cargo test\nfrom the crate".to_string()),
        },
    );
    let surface = state.overlays.top_surface().cloned();
    let rows = surface
        .map(|surface| plasma_tui_core::surface_rows(&state, &surface).len())
        .unwrap_or_default();
    assert_eq!(rows, 3);
}

#[test]
fn session_commands_without_a_session_say_so() {
    let mut state = AppState {
        unsupported: Unsupported(&[]),
        ..AppState::default()
    };
    for name in [
        "/fork",
        "/compact",
        "/interrupt",
        "/undo",
        "/btw hi",
        "/export",
    ] {
        assert!(submitted(&mut state, name).is_empty(), "{name}");
        assert!(
            state
                .notice
                .as_ref()
                .map(|notice| notice.text.as_str())
                .is_some_and(|notice| notice.contains("needs a session")),
            "{name}: {:?}",
            state.notice
        );
    }
}

#[test]
fn interrupt_stops_the_active_session_on_request() {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/interrupt"),
        vec![Effect::Interrupt {
            session_id: "ses_1".to_string()
        }]
    );
}

#[test]
fn undo_takes_back_the_newest_delivered_prompt_and_restores_its_text() -> Test {
    let mut state = full();
    load_messages(
        &mut state,
        "ses_1",
        vec![
            common::user_message("msg_1", "first", 1.0)?,
            common::assistant_message("msg_2", 2.0, "done")?,
            common::user_message("msg_3", "second", 3.0)?,
            common::assistant_message("msg_4", 4.0, "also done")?,
        ],
    );
    let effects = submitted(&mut state, "/undo");
    assert_eq!(
        effects,
        vec![Effect::Undo {
            session_id: "ses_1".to_string(),
            message_id: "msg_3".to_string(),
            text: "second".to_string(),
            queued: false,
            running: false,
        }]
    );
    update(
        &mut state,
        Msg::Undone {
            session_id: "ses_1".to_string(),
            message_id: "msg_3".to_string(),
            text: "second".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "second");
    let ids: Vec<&str> = state
        .transcript
        .messages("ses_1")
        .iter()
        .filter(|message| !message.local)
        .map(|message| message.id.as_str())
        .collect();
    assert_eq!(ids, vec!["msg_1", "msg_2"]);

    let effects = update(
        &mut state,
        Msg::Redone {
            session_id: "ses_1".to_string(),
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::FetchMessages { session_id, .. }] if session_id == "ses_1"
    ));
    Ok(())
}

#[test]
fn undo_skips_a_background_agent_notification() -> Test {
    let mut state = full();
    load_messages(
        &mut state,
        "ses_1",
        vec![
            common::user_message("msg_1", "first", 1.0)?,
            common::user_message(
                "msg_2",
                "<task-notification>\n<task-id>tsk_1</task-id>\n<summary>Agent \"map\" completed</summary>\n</task-notification>",
                2.0,
            )?,
        ],
    );
    assert!(matches!(
        submitted(&mut state, "/undo").as_slice(),
        [Effect::Undo { message_id, .. }] if message_id == "msg_1"
    ));
    Ok(())
}

#[test]
fn a_command_the_server_cannot_answer_is_hidden_and_refused() {
    let mut state = ready();
    assert!(submitted(&mut state, "/fork").is_empty());
    assert_eq!(last_notice(&state), "/fork is not available in this build");
    let rows = plasma_tui_core::overlay::command_rows(&state);
    assert!(!rows.iter().any(|row| row.id == "fork"));
    assert!(rows.iter().any(|row| row.id == "undo"));
    assert!(!help_rows(&state).iter().any(|row| row.id == "fork"));
}

#[test]
fn connect_sends_a_key_that_never_enters_history() -> Test {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/connect"),
        vec![Effect::FetchIntegrations]
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Connect));
    update(
        &mut state,
        Msg::IntegrationsLoaded(vec![serde_json::from_value(json!({
            "id": "openai",
            "name": "OpenAI",
            "methods": [{ "type": "key" }],
            "connections": []
        }))?]),
    );
    state.composer.set_draft("/connect openai sk-secret");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert_eq!(
        effects,
        vec![Effect::ConnectKey {
            integration: "openai".to_string(),
            key: "sk-secret".to_string(),
        }]
    );
    assert!(
        state
            .composer
            .editor()
            .history()
            .iter()
            .all(|entry| !entry.contains("sk-secret")),
        "the key is not in the prompt history"
    );
    Ok(())
}

#[test]
fn a_picked_skill_starts_its_slash_command_in_the_draft() -> Test {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/skills"),
        vec![Effect::FetchSkills, Effect::FetchCommands]
    );
    update(
        &mut state,
        Msg::SkillsLoaded(vec![serde_json::from_value(json!({
            "id": "review-code",
            "name": "review-code",
            "path": "/skills/review-code/SKILL.md",
            "scope": "user"
        }))?]),
    );
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "/review-code ");
    Ok(())
}

#[test]
fn the_skills_overlay_shows_hints_and_plugins_and_leaves_out_model_only_skills() -> Test {
    let mut state = full();
    submitted(&mut state, "/skills");
    let skills = json!([
        { "id": "ship", "name": "ship", "description": "Ship it", "args": "[version]",
          "path": "/p/ship", "scope": "project" },
        { "id": "kit:go", "name": "kit:go", "args": "[where]", "plugin": "kit",
          "path": "/p/kit", "scope": "plugin" },
        { "id": "plain", "name": "plain", "path": "/p/plain", "scope": "user" },
        { "id": "agent-only", "name": "agent-only", "description": "Model only",
          "userInvocable": false, "path": "/p/a", "scope": "user" },
    ]);
    update(
        &mut state,
        Msg::SkillsLoaded(serde_json::from_value(skills)?),
    );
    let rows = plasma_tui_core::overlay::skill_rows(&state);
    let seen: Vec<(&str, Option<&str>)> = rows
        .iter()
        .map(|row| (row.id.as_str(), row.detail.as_deref()))
        .collect();
    assert_eq!(
        seen,
        [
            ("ship", Some("project · [version] · Ship it")),
            ("kit:go", Some("plugin kit · [where]")),
            ("plain", Some("user · /p/plain")),
        ]
    );
    Ok(())
}

#[test]
fn a_model_only_skill_is_not_a_slash_command_and_a_namespaced_one_is() -> Test {
    let mut state = full();
    state.unsupported = plasma_tui_core::Unsupported(&[]);
    submitted(&mut state, "/skills");
    update(
        &mut state,
        Msg::SkillsLoaded(serde_json::from_value(json!([
            { "id": "agent-only", "name": "agent-only", "userInvocable": false, "path": "/a" },
            { "id": "kit:go", "name": "kit:go", "path": "/k", "scope": "plugin" },
        ]))?),
    );
    assert!(plasma_tui_core::is_known_skill(
        &state.catalog.skills.items,
        "KIT:go"
    ));
    assert!(!plasma_tui_core::is_known_skill(
        &state.catalog.skills.items,
        "agent-only"
    ));
    Ok(())
}

#[test]
fn the_cheatsheet_slash_section_is_generated_from_the_manifest() -> Test {
    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/cheatsheet.md");
    let page = std::fs::read_to_string(&path)?;
    let start = "<!-- commands:start (generated from crates/plasma-tui-core/src/commands.rs) -->\n";
    let end = "<!-- commands:end -->";
    let (head, rest) = page
        .split_once(start)
        .ok_or("the start marker is present")?;
    let (current, tail) = rest.split_once(end).ok_or("the end marker is present")?;
    let generated = format!("\n{}", plasma_tui_core::commands::cheatsheet());
    if std::env::var_os("PLASMA_UPDATE_CHEATSHEET").is_some() {
        std::fs::write(&path, format!("{head}{start}{generated}{end}{tail}"))?;
        return Ok(());
    }
    assert_eq!(
        current, generated,
        "docs/cheatsheet.md is stale; run PLASMA_UPDATE_CHEATSHEET=1 cargo test -p plasma-tui-core --test commands"
    );
    Ok(())
}

fn integration(
    id: &str,
    methods: Value,
) -> Result<plasma_protocol::IntegrationInfo, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(json!({
        "id": id,
        "name": id,
        "methods": methods,
        "connections": []
    }))?)
}

#[test]
fn effort_opens_a_picker_and_sets_the_session_models_effort() -> Test {
    let mut state = ready();
    let mut info = session_info("ses_1", None, "", 1.0, 0.0)?;
    info.model = Some(ModelRef {
        id: "sonnet".to_string(),
        provider_id: "anthropic".to_string(),
        variant: None,
    });
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    let mut sonnet = model("sonnet", "anthropic")?;
    sonnet.variants = serde_json::from_value(json!([{ "id": "low" }, { "id": "high" }]))?;
    update(&mut state, Msg::ModelsLoaded(vec![sonnet]));
    assert!(submitted(&mut state, "/effort").is_empty());
    assert_eq!(state.overlays.top(), Some(Overlay::Effort));
    let rows = match plasma_tui_core::overlay::rows(&state, Overlay::Effort, "") {
        plasma_tui_core::overlay::Rows::Items(rows) => rows,
        other => return Err(format!("{other:?}").into()),
    };
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["low", "high"]);
    state.overlays.pop();
    assert_eq!(
        submitted(&mut state, "/effort high"),
        vec![Effect::SelectModel(plasma_protocol::ModelSelectionUpdate {
            session_id: Some("ses_1".into()),
            model: None,
            effort: Some("high".into())
        })]
    );
    update(
        &mut state,
        Msg::ModelSelectionSaved {
            session_id: Some("ses_1".into()),
            result: Ok(plasma_protocol::ModelSelection {
                revision: 2,
                model: plasma_tui_core::parse_model_slug("anthropic/sonnet#high"),
            }),
        },
    );
    update(
        &mut state,
        Msg::ModelSelectionLoaded(plasma_protocol::ModelSelection {
            revision: 1,
            model: plasma_tui_core::parse_model_slug("anthropic/sonnet#low"),
        }),
    );
    assert!(state.notice.is_none());
    assert!(
        state
            .footer()
            .model
            .as_deref()
            .is_some_and(|model| model.ends_with("sonnet#high"))
    );
    assert!(submitted(&mut state, "/effort max").is_empty());
    assert!(last_notice(&state).contains("no effort max"));
    Ok(())
}

#[test]
fn connect_runs_oauth_and_a_code_finishes_it() -> Test {
    let mut state = full();
    submitted(&mut state, "/connect");
    update(
        &mut state,
        Msg::IntegrationsLoaded(vec![
            integration(
                "copilot",
                json!([{ "type": "oauth", "id": "device", "label": "GitHub" }]),
            )?,
            integration("openai", json!([{ "type": "key", "label": "API key" }]))?,
        ]),
    );
    let surface = state
        .overlays
        .top_surface()
        .ok_or("the connect overlay is open")?;
    let rows = plasma_tui_core::surface_rows(&state, surface);
    let ids: Vec<&str> = rows.items().iter().map(|row| row.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["copilot", "openai"],
        "every integration is listed"
    );
    let effects = update(&mut state, Msg::OverlayAccept);
    assert_eq!(
        effects,
        vec![Effect::ConnectOAuth {
            integration: "copilot".to_string(),
            method: "device".to_string(),
        }]
    );
    let attempt = serde_json::from_value(json!({
        "attemptID": "att_1",
        "url": "https://example.test/device",
        "instructions": "enter the code shown",
        "mode": "code",
        "time": { "created": 1_000.0, "expires": 600_000.0 }
    }))?;
    let effects = update(
        &mut state,
        Msg::OAuthStarted {
            integration: "copilot".to_string(),
            attempt,
        },
    );
    assert_eq!(
        effects,
        vec![Effect::AwaitOAuth {
            integration: "copilot".to_string(),
            attempt: "att_1".to_string(),
        }],
        "a code attempt also waits for the browser to finish it"
    );
    assert!(
        notices(&state)
            .iter()
            .any(|text| text.contains("https://example.test/device"))
    );
    assert_eq!(
        submitted(&mut state, "/connect copilot ABCD-1234"),
        vec![Effect::CompleteOAuth {
            integration: "copilot".to_string(),
            attempt: "att_1".to_string(),
            code: "ABCD-1234".to_string(),
        }]
    );
    Ok(())
}

#[test]
fn a_key_is_never_sent_as_the_code_of_an_expired_or_spent_attempt() -> Test {
    let started = |expires: f64| -> Result<Msg, serde_json::Error> {
        Ok(Msg::OAuthStarted {
            integration: "openai".to_string(),
            attempt: serde_json::from_value(json!({
                "attemptID": "att_1",
                "url": "https://example.test/device",
                "instructions": "",
                "mode": "code",
                "time": { "created": 1_000.0, "expires": expires }
            }))?,
        })
    };
    let key = || {
        vec![Effect::ConnectKey {
            integration: "openai".to_string(),
            key: "sk-test".to_string(),
        }]
    };
    let mut state = full();
    update(&mut state, started(4_000.0)?);
    update(&mut state, Msg::Tick { now: 5_000.0 });
    assert_eq!(
        submitted(&mut state, "/connect openai sk-test"),
        key(),
        "an expired attempt no longer takes the text as its code"
    );
    assert_eq!(state.oauth, None);

    update(&mut state, started(600_000.0)?);
    update(
        &mut state,
        Msg::IntegrationConnected {
            integration: "openai".to_string(),
        },
    );
    assert_eq!(state.oauth, None, "a connect by another path spends it");
    assert_eq!(submitted(&mut state, "/connect openai sk-test"), key());
    Ok(())
}

#[test]
fn cd_moves_the_session_or_switches_the_location_before_one_exists() -> Test {
    let mut state = ready();
    assert_eq!(
        submitted(&mut state, "/cd ../other"),
        vec![Effect::MoveSession {
            session_id: "ses_1".to_string(),
            directory: "../other".to_string(),
        }],
        "the server resolves a move against the session's directory"
    );
    assert!(submitted(&mut state, "/cd").is_empty());
    assert_eq!(
        last_notice(&state),
        "/cd takes a directory: /cd <directory>"
    );

    submitted(&mut state, "/new");
    update(
        &mut state,
        Msg::LocationLoaded(Box::new(serde_json::from_value(json!({
            "directory": "/work/proj/app",
            "project": { "id": "prj_1", "directory": "/work/proj", "canonical": "/work/proj" }
        }))?)),
    );
    assert_eq!(
        submitted(&mut state, "/cd ../lib/./src"),
        vec![Effect::ChangeLocation {
            directory: "/work/proj/lib/src".to_string(),
        }]
    );
    Ok(())
}
