//! The slash-command manifest: parsing, the effect each command emits, the
//! help sheet and the generated cheatsheet section.

mod common;

use common::{Test, load_messages, model, ready, session_info, submitted};
use plasma_protocol::{AgentInfo, ModelRef, SessionInfo};
use plasma_tui_core::goal::{self, GoalCommand};
use plasma_tui_core::{
    AppState, BlockKind, COMMANDS, Effect, ExportFormat, Msg, Overlay, RowKind, Scope, Unsupported,
    help_rows, update,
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
fn every_name_and_alias_is_unique() {
    let mut seen = BTreeSet::new();
    for spec in COMMANDS {
        for name in std::iter::once(spec.name).chain(spec.aliases.iter().copied()) {
            assert!(seen.insert(name), "/{name} is listed twice");
            assert_eq!(plasma_tui_core::commands::find(name), Some(spec));
        }
    }
    for required in [
        "exit",
        "quit",
        "clear",
        "new",
        "sessions",
        "models",
        "settings",
        "goal",
        "agents",
        "skills",
        "btw",
        "fork",
        "undo",
        "revert",
        "compact",
        "review",
        "theme",
        "connect",
        "mcp",
        "export",
        "init",
        "workflows",
        "fullscreen",
        "mode",
        "help",
    ] {
        assert!(seen.contains(required), "/{required} is in the manifest");
    }
}

#[test]
fn exit_quit_and_q_quit() {
    for name in ["/exit", "/quit", "/q"] {
        let mut state = ready();
        assert_eq!(submitted(&mut state, name), vec![Effect::Quit], "{name}");
        assert_eq!(state.composer.draft(), "");
    }
}

#[test]
fn a_word_without_a_slash_stays_a_prompt() {
    let mut state = ready();
    let effects = submitted(&mut state, "clear");
    assert!(
        matches!(effects.as_slice(), [Effect::AdmitPrompt { text, .. }] if text == "clear"),
        "{effects:?}"
    );
    assert_eq!(
        last_notice(&state),
        "clear was sent as a prompt; /clear runs the command"
    );
    submitted(&mut state, "clear the cache please");
    assert_eq!(
        notices(&state).len(),
        1,
        "a sentence gets no hint: {:?}",
        notices(&state)
    );
}

#[test]
fn slash_results_stay_out_of_the_transcript() {
    let mut state = ready();
    submitted(&mut state, "/theme mono");
    submitted(&mut state, "/theme mono");
    submitted(&mut state, "/claer");
    assert!(state.blocks().is_empty());
    assert!(last_notice(&state).contains("did you mean /clear?"));
}

#[test]
fn an_unknown_command_suggests_the_closest_name() {
    let mut state = ready();
    assert!(submitted(&mut state, "/claer").is_empty());
    assert_eq!(state.composer.draft(), "/claer", "the text stays to fix it");
    assert!(
        last_notice(&state).contains("did you mean /clear?"),
        "{:?}",
        notices(&state)
    );

    assert!(submitted(&mut state, "/sesions").is_empty());
    assert!(last_notice(&state).contains("did you mean /sessions?"));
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
    for spec in COMMANDS {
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
    assert!(sessions.contains("(also /resume, /continue)"), "{sessions}");

    // The live keymap wins over the manifest default, and an unbound id
    // shows no chord.
    state
        .keybinds
        .insert("session.list".to_string(), "ctrl+o".to_string());
    state
        .keybinds
        .insert("model.list".to_string(), String::new());
    let rows = help_rows(&state);
    let detail = |id: &str| {
        rows.iter()
            .find(|row| row.id == id)
            .and_then(|row| row.detail.clone())
            .unwrap_or_default()
    };
    assert!(detail("sessions").starts_with("ctrl+o · "));
    assert!(!detail("models").contains("ctrl+t"));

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
fn the_help_key_rows_follow_rebinding_and_name_every_fixed_key() {
    let mut state = ready();
    state
        .keybinds
        .insert("workflow.pause".to_string(), "z".to_string());
    state
        .keybinds
        .insert("session.interrupt".to_string(), "ctrl+k".to_string());
    let rows = help_rows(&state);
    let row = |id: &str| {
        rows.iter()
            .find(|row| row.id == id)
            .map(|row| (row.title.clone(), row.detail.clone().unwrap_or_default()))
            .unwrap_or_default()
    };
    assert_eq!(row("key:workflow.pause").0, "z");
    assert_eq!(row("key:workflow.stop").0, "x");
    assert_eq!(row("key:workflow.save").0, "s");
    assert_eq!(row("key:session.interrupt").0, "ctrl+k");
    assert_eq!(
        row("key:ctrl+c").0,
        "ctrl+c",
        "ctrl+c keeps its fixed three-way row"
    );
    assert!(row("key:!").1.contains("shell mode"));
    assert!(row("key:alt+enter · ctrl+j").1.contains("newline"));
    assert!(
        row("key:workflow.approvals").1.contains("approvals")
            && row("key:x · d").1.contains("revoke"),
        "the approvals key and its revoke keys are on the sheet"
    );
    let defaults = help_rows(&ready());
    assert_eq!(
        defaults.iter().filter(|row| row.title == "ctrl+c").count(),
        1,
        "the default interrupt chord is listed once"
    );
    assert!(row("key:enter").1.contains("empty draft"));
    assert!(
        row("key:click")
            .1
            .contains("expand or collapse a tool call"),
        "a click expands one item in place"
    );
    assert!(
        !defaults.iter().any(|row| row.title == "ctrl+o"),
        "ctrl+o no longer opens a run detail"
    );
}

#[test]
fn server_commands_join_the_help_sheet_under_their_own_title() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::CommandsLoaded(vec![serde_json::from_value(
            json!({ "name": "deploy", "description": "ship it" }),
        )?]),
    );
    let rows = help_rows(&state);
    let title = rows
        .iter()
        .position(|row| row.title == "server commands")
        .ok_or("a server section")?;
    assert_eq!(rows[title + 1].id, "deploy");
    Ok(())
}

#[test]
fn new_leaves_the_session_and_the_next_prompt_carries_its_agent_and_model() -> Test {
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
            model: Some(ModelRef {
                id: "m".to_string(),
                provider_id: "p".to_string(),
                variant: None,
            }),
        }]
    );
    Ok(())
}

#[test]
fn clear_is_new_plus_a_clean_screen() {
    let mut state = ready();
    assert_eq!(submitted(&mut state, "/clear"), vec![Effect::ClearScreen]);
    assert_eq!(state.active_session(), None);
}

#[test]
fn sessions_and_its_aliases_open_the_switcher() {
    for name in ["/sessions", "/resume", "/continue"] {
        let mut state = ready();
        let effects = submitted(&mut state, name);
        assert_eq!(state.overlays.top(), Some(Overlay::Sessions), "{name}");
        assert_eq!(effects, vec![Effect::FetchSessions { limit: 50 }]);
    }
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
        vec![
            Effect::SwitchModel {
                session_id: "ses_1".to_string(),
                model: ModelRef {
                    id: "gpt".to_string(),
                    provider_id: "openai".to_string(),
                    variant: None,
                },
            },
            Effect::PersistModel("openai/gpt".to_string()),
        ]
    );
    let effects = submitted(&mut state, "/models sonnet");
    assert!(matches!(
        effects.as_slice(),
        [Effect::SwitchModel { model, .. }, Effect::PersistModel(_)] if model.provider_id == "anthropic"
    ));
    assert!(submitted(&mut state, "/models nothing-like-it").is_empty());
    assert!(last_notice(&state).contains("no model matches"));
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
        vec![Effect::PersistModel("openai/gpt".to_string())]
    );
    assert_eq!(state.overlays.top(), None);
    let carried = state.carry.model.clone().ok_or("the pick is carried")?;
    assert_eq!(
        format!("{}/{}", carried.provider_id, carried.id),
        "openai/gpt"
    );
    assert_eq!(
        state.notice.as_ref().map(|notice| notice.text.as_str()),
        Some("the next session starts on openai/gpt")
    );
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
    assert_eq!(
        submitted(&mut state, "/agents build"),
        vec![Effect::SwitchAgent {
            session_id: "ses_1".to_string(),
            agent: "build".to_string(),
        }]
    );
    assert!(submitted(&mut state, "/agents biuld").is_empty());
    assert!(last_notice(&state).contains("did you mean build?"));
    Ok(())
}

#[test]
fn settings_change_and_persist_client_preferences() -> Test {
    let mut state = ready();
    assert!(submitted(&mut state, "/settings").is_empty());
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

/// Moves the `/settings` cursor onto the row `id`.
fn select_setting(state: &mut AppState, id: &str) -> Test {
    for _ in 0..64 {
        let at = state
            .overlays
            .top_surface()
            .and_then(|s| {
                plasma_tui_core::surface_rows(state, s)
                    .items()
                    .get(s.selected())
                    .map(|row| row.id.clone())
            })
            .ok_or("no settings")?;
        if at == id {
            return Ok(());
        }
        update(state, Msg::OverlayMove { delta: 1 });
    }
    Err(format!("no row {id}").into())
}

#[test]
fn every_settings_row_changes_or_says_where_it_is_set() -> Test {
    let mut state = ready();
    assert!(submitted(&mut state, "/settings").is_empty());

    select_setting(&mut state, "info:fast")?;
    let effects = update(&mut state, Msg::OverlayAccept);
    assert!(
        matches!(effects.as_slice(), [Effect::UpdateSession { metadata: Some(m), .. }] if m["fast"] == true),
        "{effects:?}"
    );
    let effects = update(&mut state, Msg::OverlaySideways { delta: 1 });
    assert!(
        matches!(effects.as_slice(), [Effect::UpdateSession { metadata: Some(m), .. }] if m["fast"] == false),
        "right toggles it back: {effects:?}"
    );

    select_setting(&mut state, "info:reasoning here")?;
    update(&mut state, Msg::OverlayAccept);
    assert!(!state.overlays.reasoning_visible("ses_1"));

    select_setting(&mut state, "info:goal")?;
    update(&mut state, Msg::OverlayAccept);
    assert_ne!(state.overlays.top(), Some(Overlay::Settings));
    assert_eq!(
        state.composer.draft(),
        "/goal ",
        "the goal row starts the command"
    );

    state.composer.set_draft("");
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Settings,
        },
    );
    select_setting(&mut state, "info:connection")?;
    update(&mut state, Msg::OverlayAccept);
    assert!(
        last_notice(&state).contains("restart the server"),
        "{}",
        last_notice(&state)
    );
    Ok(())
}

#[test]
fn theme_picks_a_tier_by_name_or_from_the_list() {
    let mut state = ready();
    assert!(submitted(&mut state, "/themes").is_empty());
    assert_eq!(state.overlays.top(), Some(Overlay::Themes));
    update(&mut state, Msg::PopOverlay);
    let effects = submitted(&mut state, "/theme mono");
    assert_eq!(
        effects,
        vec![Effect::PersistSettings(plasma_tui_core::Settings {
            theme: Some("mono".to_string()),
            ..Default::default()
        })]
    );
    assert!(submitted(&mut state, "/theme neon").is_empty());
    assert!(last_notice(&state).contains("not neon"));
}

#[test]
fn goal_commands_parse_like_the_schema() {
    assert_eq!(goal::parse(""), GoalCommand::Status);
    assert_eq!(goal::parse(" status "), GoalCommand::Status);
    assert_eq!(goal::parse("CLEAR"), GoalCommand::Clear);
    assert_eq!(goal::parse("pause"), GoalCommand::Pause);
    assert_eq!(goal::parse("resume"), GoalCommand::Resume);
    assert_eq!(
        goal::parse("  ship the release  "),
        GoalCommand::Set("ship the release".to_string())
    );
    let metadata = json!({
        "pinned": true,
        "goal": {
            "text": "ship",
            "status": "active",
            "acceptance": ["tests pass", "docs updated"],
            "evidence": { "tests pass": { "status": "met", "evidence": "ci", "time": 1.0 } }
        }
    });
    assert_eq!(
        goal::summary(Some(&metadata)),
        "Goal active: ship (1/2 criteria met)"
    );
    assert_eq!(goal::summary(None), "No goal set");
    assert_eq!(
        goal::with_goal(Some(&metadata), None),
        json!({ "pinned": true })
    );
    let running =
        json!({ "goal": { "text": "ship", "status": "active", "loop": { "n": 3, "idle": 0 } } });
    assert_eq!(
        goal::summary(Some(&running)),
        "Goal active: ship (3 continuations)"
    );
    let stopped =
        json!({ "goal": { "text": "ship", "status": "paused", "reason": "interrupted" } });
    assert_eq!(
        goal::summary(Some(&stopped)),
        "Goal paused: ship (interrupted)"
    );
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
    assert_eq!(last_notice(&state), "No goal set");

    let effects = submitted(&mut state, "/goal ship the release");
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
    assert_eq!(last_notice(&state), "Goal active: ship the release");

    let effects = submitted(&mut state, "/goal pause");
    assert!(matches!(
        effects.as_slice(),
        [Effect::UpdateSession { metadata: Some(metadata), .. }]
            if metadata["goal"]["status"] == "paused" && metadata["pinned"] == true
    ));
    assert!(submitted(&mut state, "/goal pause").is_empty());
    assert!(last_notice(&state).contains("only an active goal"));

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
    assert!(submitted(&mut state, "/goal clear").is_empty());
    assert_eq!(last_notice(&state), "No goal set");
    Ok(())
}

#[test]
fn goal_is_refused_on_a_child_session() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(with_metadata("ses_1", Some("ses_0"), json!({}))?)),
    );
    assert!(submitted(&mut state, "/goal ship").is_empty());
    assert!(last_notice(&state).contains("top-level session"));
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
        .map(|surface| plasma_tui_core::surface_rows(&state, &surface))
        .map(|rows| {
            rows.items()
                .iter()
                .map(|row| row.title.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    assert_eq!(
        rows,
        vec![
            "btw: what is the test command?",
            "cargo test",
            "from the crate"
        ]
    );

    assert!(submitted(&mut state, "/btw").is_empty());
    assert!(last_notice(&state).contains("takes a question"));
}

#[test]
fn fork_compact_redo_retry_and_rename_reach_the_server() {
    let mut state = full();
    let session_id = "ses_1".to_string();
    assert_eq!(
        submitted(&mut state, "/fork"),
        vec![Effect::ForkSession {
            session_id: session_id.clone()
        }]
    );
    assert_eq!(
        submitted(&mut state, "/compact"),
        vec![Effect::Compact {
            session_id: session_id.clone()
        }]
    );
    assert_eq!(
        submitted(&mut state, "/redo"),
        vec![Effect::Redo {
            session_id: session_id.clone()
        }]
    );
    assert_eq!(
        submitted(&mut state, "/retry"),
        vec![Effect::RetryNow {
            session_id: session_id.clone()
        }]
    );
    assert_eq!(
        submitted(&mut state, "/rename Release prep"),
        vec![Effect::UpdateSession {
            session_id,
            title: Some("Release prep".to_string()),
            metadata: None,
        }]
    );
    assert_eq!(
        state
            .sessions
            .get("ses_1")
            .and_then(|summary| summary.title.clone()),
        Some("Release prep".to_string())
    );
}

#[test]
fn a_forked_session_is_selected() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionForked(Box::new(session_info("ses_fork", None, "copy", 2.0, 0.0)?)),
    );
    assert_eq!(state.active_session(), Some("ses_fork"));
    Ok(())
}

#[test]
fn session_commands_without_a_session_say_so() {
    let mut state = AppState {
        unsupported: Unsupported(&[]),
        ..AppState::default()
    };
    for name in [
        "/fork", "/compact", "/undo", "/btw hi", "/export", "/review",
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
    let effects = submitted(&mut state, "/revert");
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
fn undo_without_a_revert_refuses_a_delivered_prompt_and_keeps_the_turn() -> Test {
    let mut state = ready();
    load_messages(
        &mut state,
        "ses_1",
        vec![
            common::user_message("msg_1", "first", 1.0)?,
            common::assistant_message("msg_2", 2.0, "done")?,
        ],
    );
    common::send_json(
        &mut state,
        "evt_running",
        "session.execution.started",
        3.0,
        json!({ "sessionID": "ses_1" }),
    )?;
    assert!(state.sessions.is_running("ses_1"));
    assert!(submitted(&mut state, "/undo").is_empty());
    assert_eq!(last_notice(&state), "/undo is not available in this build");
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
fn undo_with_nothing_to_take_back_says_so() {
    let mut state = ready();
    assert!(submitted(&mut state, "/undo").is_empty());
    assert_eq!(last_notice(&state), "nothing to undo");
}

#[test]
fn review_and_init_run_on_the_server() {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/review branch"),
        vec![Effect::RunCommand {
            session_id: "ses_1".to_string(),
            name: "review".to_string(),
            text: "branch".to_string(),
        }]
    );
    assert_eq!(
        submitted(&mut state, "/init"),
        vec![Effect::RunCommand {
            session_id: "ses_1".to_string(),
            name: "init".to_string(),
            text: String::new(),
        }]
    );
    assert!(
        COMMANDS
            .iter()
            .filter(|spec| spec.scope == Scope::Server)
            .all(|spec| ["review", "init"].contains(&spec.name))
    );
}

#[test]
fn export_writes_markdown_or_json() {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/export"),
        vec![Effect::ExportSession {
            session_id: "ses_1".to_string(),
            format: ExportFormat::Markdown,
        }]
    );
    assert_eq!(
        submitted(&mut state, "/export json"),
        vec![Effect::ExportSession {
            session_id: "ses_1".to_string(),
            format: ExportFormat::Json,
        }]
    );
    assert!(submitted(&mut state, "/export pdf").is_empty());
}

#[test]
fn login_custom_installs_a_provider_and_keeps_the_key_out_of_history() -> Test {
    let mut state = full();
    assert!(submitted(&mut state, "/login custom box").is_empty());
    assert!(last_notice(&state).contains("/login custom <name> <base-url> [key]"));
    assert_eq!(
        submitted(
            &mut state,
            "/login custom box http://127.0.0.1:8000/v1 sk-box"
        ),
        vec![Effect::ConnectCustom {
            name: "box".to_string(),
            base_url: "http://127.0.0.1:8000/v1".to_string(),
            key: Some("sk-box".to_string()),
        }]
    );
    assert!(
        state
            .composer
            .editor()
            .history()
            .iter()
            .all(|entry| !entry.contains("sk-box"))
    );
    assert_eq!(
        submitted(&mut state, "/login custom local http://127.0.0.1:1234/v1"),
        vec![Effect::ConnectCustom {
            name: "local".to_string(),
            base_url: "http://127.0.0.1:1234/v1".to_string(),
            key: None,
        }]
    );
    Ok(())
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
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "/login openai ");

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
    let effects = update(
        &mut state,
        Msg::IntegrationConnected {
            integration: "openai".to_string(),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::FetchIntegrations, Effect::FetchModels]
    );
    Ok(())
}

#[test]
fn mcp_lists_servers_and_enter_toggles_one() -> Test {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/mcps"),
        vec![Effect::FetchMcp, Effect::FetchMcpCandidates]
    );
    update(
        &mut state,
        Msg::McpLoaded(vec![
            serde_json::from_value(
                json!({ "name": "github", "status": { "status": "connected" } }),
            )?,
            serde_json::from_value(
                json!({ "name": "linear", "status": { "status": "failed", "error": "timeout" } }),
            )?,
        ]),
    );
    assert_eq!(
        update(&mut state, Msg::OverlayAccept),
        vec![Effect::ToggleMcp {
            name: "github".to_string(),
            connect: false,
        }]
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(
        update(&mut state, Msg::OverlayAccept),
        vec![Effect::ToggleMcp {
            name: "linear".to_string(),
            connect: true,
        }]
    );
    assert_eq!(update(&mut state, Msg::McpChanged), vec![Effect::FetchMcp]);
    Ok(())
}

#[test]
fn a_picked_skill_is_mentioned_and_attached_to_the_prompt() -> Test {
    let mut state = full();
    assert_eq!(submitted(&mut state, "/skills"), vec![Effect::FetchSkills]);
    update(
        &mut state,
        Msg::SkillsLoaded(vec![serde_json::from_value(json!({
            "id": "skl_review",
            "name": "review-code",
            "path": "/skills/review-code/SKILL.md",
            "scope": "user"
        }))?]),
    );
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "@review-code ");
    state.composer.editor_mut().insert("the diff");
    let effects = update(&mut state, Msg::SubmitPrompt);
    let Some(Effect::AdmitPrompt { skills, .. }) = effects.first() else {
        return Err(format!("expected an admission, got {effects:?}").into());
    };
    assert_eq!(
        skills,
        &vec![plasma_tui_core::AttachedSkill {
            id: "skl_review".to_string(),
            name: "review-code".to_string(),
            start: 0,
            end: 12,
        }]
    );
    Ok(())
}

#[test]
fn tasks_workflows_and_approvals_open_their_overlays() {
    let mut state = ready();
    submitted(&mut state, "/tasks");
    assert_eq!(state.overlays.top(), Some(Overlay::Agents));
    submitted(&mut state, "/workflows");
    assert_eq!(state.overlays.top(), Some(Overlay::Workflows));
    submitted(&mut state, "/approvals");
    assert_eq!(state.overlays.top(), Some(Overlay::Approvals));
}

#[test]
fn the_screen_commands_switch_without_a_session() {
    let mut state = AppState::default();
    assert_eq!(
        submitted(&mut state, "/fullscreen"),
        vec![Effect::SetScreen {
            mode: Some(plasma_tui_core::ScreenMode::Fullscreen)
        }]
    );
    assert_eq!(
        submitted(&mut state, "/mode"),
        vec![Effect::SetScreen { mode: None }]
    );
    assert!(submitted(&mut state, "/mode sideways").is_empty());
    assert_eq!(
        submitted(&mut state, "/reload"),
        vec![Effect::ReloadLocation]
    );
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
fn context_diff_and_status_read_the_server() {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/context"),
        vec![Effect::FetchContext {
            session_id: "ses_1".to_string()
        }]
    );
    assert_eq!(
        submitted(&mut state, "/diff"),
        vec![Effect::FetchDiff {
            session_id: "ses_1".to_string()
        }]
    );
    assert_eq!(submitted(&mut state, "/status"), vec![Effect::FetchStatus]);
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
    assert_eq!(ids, ["default", "low", "high"]);
    state.overlays.pop();
    assert_eq!(
        submitted(&mut state, "/effort high"),
        vec![
            Effect::SwitchModel {
                session_id: "ses_1".to_string(),
                model: ModelRef {
                    id: "sonnet".to_string(),
                    provider_id: "anthropic".to_string(),
                    variant: Some("high".to_string()),
                },
            },
            Effect::PersistModel("anthropic/sonnet#high".to_string()),
        ]
    );
    assert!(submitted(&mut state, "/effort max").is_empty());
    assert!(last_notice(&state).contains("no effort max"));
    Ok(())
}

#[test]
fn effort_marks_the_models_default_and_says_when_it_has_none() -> Test {
    let mut state = ready();
    let mut info = session_info("ses_1", None, "", 1.0, 0.0)?;
    info.model = Some(ModelRef {
        id: "gpt-x".to_string(),
        provider_id: "gw".to_string(),
        variant: None,
    });
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    let mut gpt = model("gpt-x", "gw")?;
    gpt.variants = serde_json::from_value(json!([
        { "id": "none" }, { "id": "low" }, { "id": "xhigh", "default": true }
    ]))?;
    let plain = model("plain", "gw")?;
    update(&mut state, Msg::ModelsLoaded(vec![gpt, plain]));
    let rows = match plasma_tui_core::overlay::rows(&state, Overlay::Effort, "") {
        plasma_tui_core::overlay::Rows::Items(rows) => rows,
        other => return Err(format!("{other:?}").into()),
    };
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["default", "none", "low", "xhigh"]);
    let marked: Vec<&str> = rows
        .iter()
        .filter(|r| {
            r.detail
                .as_deref()
                .is_some_and(|d| d.contains("the model's default"))
        })
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(marked, ["xhigh"]);
    assert!(submitted(&mut state, "/effort high").is_empty());
    assert!(last_notice(&state).contains("it offers none, low, xhigh"));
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
        submitted(&mut state, "/login copilot ABCD-1234"),
        vec![Effect::CompleteOAuth {
            integration: "copilot".to_string(),
            attempt: "att_1".to_string(),
            code: "ABCD-1234".to_string(),
        }]
    );
    assert_eq!(
        submitted(&mut state, "/connect openai sk-test"),
        vec![Effect::ConnectKey {
            integration: "openai".to_string(),
            key: "sk-test".to_string(),
        }]
    );
    let auto = serde_json::from_value(json!({
        "attemptID": "att_2",
        "url": "https://example.test/login",
        "instructions": "",
        "mode": "auto",
        "time": { "created": 1_000.0, "expires": 600_000.0 }
    }))?;
    assert_eq!(
        update(
            &mut state,
            Msg::OAuthStarted {
                integration: "copilot".to_string(),
                attempt: auto,
            },
        ),
        vec![Effect::AwaitOAuth {
            integration: "copilot".to_string(),
            attempt: "att_2".to_string(),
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
fn the_status_report_names_the_server_and_each_mcp_server() -> Test {
    let info = serde_json::from_value(json!({
        "version": "0.1.0",
        "pid": 42,
        "urls": ["http://127.0.0.1:4096"],
        "paths": { "tmp": "/tmp" }
    }))?;
    let servers: Vec<plasma_protocol::McpServer> = serde_json::from_value(json!([
        { "name": "docs", "status": { "status": "connected" } },
        { "name": "jira", "status": { "status": "needs_auth", "error": "token expired" } }
    ]))?;
    assert_eq!(
        plasma_tui_core::report::status(&info, Ok(&servers)),
        "server 0.1.0 · pid 42 · http://127.0.0.1:4096\n  mcp docs connected\n  mcp jira needs auth: token expired"
    );
    assert_eq!(
        plasma_tui_core::report::status(&info, Ok(&[])),
        "server 0.1.0 · pid 42 · http://127.0.0.1:4096\n  no mcp servers configured"
    );
    assert_eq!(
        plasma_tui_core::report::status(&info, Err("500 Internal Server Error")),
        "server 0.1.0 · pid 42 · http://127.0.0.1:4096\n  mcp state unavailable: 500 Internal Server Error",
        "a failed read is not reported as an empty configuration"
    );
    Ok(())
}

#[test]
fn ultracode_toggles_the_session_metadata_and_keeps_the_rest() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(with_metadata(
            "ses_1",
            None,
            json!({ "pinned": true }),
        )?)),
    );
    let patch = |metadata: Value| {
        vec![Effect::UpdateSession {
            session_id: "ses_1".to_string(),
            title: None,
            metadata: Some(metadata),
        }]
    };
    assert_eq!(
        submitted(&mut state, "/ultracode"),
        patch(json!({ "pinned": true, "ultracode": true }))
    );
    assert!(last_notice(&state).starts_with("ultracode on"));
    assert_eq!(
        submitted(&mut state, "/ultracode"),
        patch(json!({ "pinned": true, "ultracode": false })),
        "without an argument it toggles the stored value"
    );
    assert_eq!(
        submitted(&mut state, "/ultracode ON"),
        patch(json!({ "pinned": true, "ultracode": true }))
    );
    assert_eq!(
        submitted(&mut state, "/ultracode on"),
        patch(json!({ "pinned": true, "ultracode": true })),
        "on keeps it on"
    );
    assert_eq!(
        submitted(&mut state, "/ultracode off"),
        patch(json!({ "pinned": true, "ultracode": false }))
    );
    assert!(submitted(&mut state, "/ultracode high").is_empty());
    assert_eq!(last_notice(&state), "/ultracode takes on or off, not high");
    Ok(())
}

#[test]
fn fast_toggles_the_session_metadata_and_shows_in_the_footer() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(with_metadata(
            "ses_1",
            None,
            json!({ "pinned": true }),
        )?)),
    );
    assert!(!state.footer().fast);
    let patch = |metadata: Value| {
        vec![Effect::UpdateSession {
            session_id: "ses_1".to_string(),
            title: None,
            metadata: Some(metadata),
        }]
    };
    assert_eq!(
        submitted(&mut state, "/fast"),
        patch(json!({ "pinned": true, "fast": true }))
    );
    assert!(last_notice(&state).starts_with("fast on"));
    assert!(state.footer().fast);
    assert_eq!(
        submitted(&mut state, "/fast off"),
        patch(json!({ "pinned": true, "fast": false }))
    );
    assert!(!state.footer().fast);
    assert!(submitted(&mut state, "/fast max").is_empty());
    assert_eq!(last_notice(&state), "/fast takes on or off, not max");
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
    for (typed, directory) in [
        ("/cd ../lib/./src", "/work/proj/lib/src"),
        ("/cd /tmp/elsewhere", "/tmp/elsewhere"),
        ("/cd ~/code", "~/code"),
    ] {
        assert_eq!(
            submitted(&mut state, typed),
            vec![Effect::ChangeLocation {
                directory: directory.to_string(),
            }],
            "{typed}"
        );
    }
    Ok(())
}

#[test]
fn save_agent_saves_the_session_agent_in_the_project_or_globally() -> Test {
    let mut state = full();
    assert_eq!(
        submitted(&mut state, "/save-agent reviewer"),
        vec![Effect::SaveAgent {
            session_id: "ses_1".to_string(),
            id: "reviewer".to_string(),
            global: false,
        }]
    );
    assert_eq!(
        submitted(&mut state, "/save-agent-global reviewer"),
        vec![Effect::SaveAgent {
            session_id: "ses_1".to_string(),
            id: "reviewer".to_string(),
            global: true,
        }]
    );
    assert!(submitted(&mut state, "/save-agent").is_empty());
    assert_eq!(
        last_notice(&state),
        "/save-agent takes an agent id: /save-agent <id>"
    );
    assert_eq!(
        update(
            &mut state,
            Msg::AgentSaved {
                id: "reviewer".to_string(),
            },
        ),
        vec![Effect::FetchAgents]
    );
    assert_eq!(last_notice(&state), "saved agent reviewer");
    Ok(())
}
