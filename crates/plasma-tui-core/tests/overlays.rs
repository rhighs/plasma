//! Overlay stack, row states, the request zone and session switching.

mod common;

use common::{
    Test, form, model, permission, ready, required_string, send_json, session_info, workflow_run,
};
use plasma_protocol::{FormValue, PermissionReply};
use plasma_tui_core::{
    AppState, CatalogPart, ConnectionStatus, Effect, Msg, Overlay, RowState, Rows, SessionStatus,
    surface_rows, update,
};
use serde_json::json;

#[test]
fn inspect_fetches_servers_and_cycles_tabs() {
    let mut state = ready();
    let effects = common::submitted(&mut state, "/inspect");
    assert_eq!(state.overlays.top(), Some(Overlay::Inspect));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::FetchMcp))
    );
    assert_eq!(
        state.overlays.top_surface().map(|s| s.inspect_tab()),
        Some(0)
    );
    update(&mut state, Msg::OverlaySideways { delta: -1 });
    assert_eq!(
        state.overlays.top_surface().map(|s| s.inspect_tab()),
        Some(3)
    );
    update(&mut state, Msg::OverlaySideways { delta: 1 });
    assert_eq!(
        state.overlays.top_surface().map(|s| s.inspect_tab()),
        Some(0)
    );
    update(&mut state, Msg::PopOverlay);
    assert_eq!(state.overlays.top(), None);
}

#[test]
fn only_the_top_overlay_owns_input_and_reopening_moves_it() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Sessions,
        },
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Models));
    assert_eq!(state.overlays.stack().len(), 2);

    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(
        state
            .overlays
            .surface(Overlay::Sessions)
            .map(|surface| surface.selected()),
        Some(0),
        "the covered overlay never moves"
    );

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Sessions,
        },
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Sessions));
    assert_eq!(state.overlays.stack().len(), 2, "no duplicate entry");

    update(&mut state, Msg::PopOverlay);
    assert_eq!(state.overlays.top(), Some(Overlay::Models));
    Ok(())
}

#[test]
fn the_session_switcher_reports_state_cost_and_activity() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionsLoaded(vec![
            session_info("ses_1", None, "parent session", 1_000.0, 0.0)?,
            session_info("ses_2", Some("ses_1"), "child session", 2_000.0, 1.25)?,
        ]),
    );
    send_json(
        &mut state,
        "evt_running",
        "session.execution.started",
        2_100.0,
        json!({ "sessionID": "ses_2" }),
    )?;

    let rows = plasma_tui_core::overlay::session_rows(&state);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].title, "child session");
    assert_eq!(rows[0].state, RowState::Running);
    assert_eq!(rows[0].cost, Some(1.25));
    assert_eq!(rows[0].updated, Some(2_000.0));

    let agents = plasma_tui_core::overlay::agent_rows(&state);
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].id, "ses_2");
    assert_eq!(agents[0].state, RowState::Running);
    Ok(())
}

#[test]
fn every_overlay_has_loading_error_empty_and_no_match_states() -> Test {
    let mut state = AppState::default();
    let effects = update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    assert_eq!(effects, vec![Effect::FetchModels]);
    let surface = state.overlays.top_surface().ok_or("models is open")?;
    assert_eq!(
        surface_rows(&state, surface),
        Rows::Loading,
        "a read in flight is its own state"
    );

    update(
        &mut state,
        Msg::CatalogFailed {
            part: CatalogPart::Models,
            error: "offline".to_string(),
        },
    );
    let surface = state.overlays.top_surface().ok_or("models is open")?;
    assert_eq!(
        surface_rows(&state, surface),
        Rows::Error("offline".to_string())
    );

    update(&mut state, Msg::ModelsLoaded(Vec::new()));
    let surface = state.overlays.top_surface().ok_or("models is open")?;
    assert_eq!(
        surface_rows(&state, surface),
        Rows::Empty("no models"),
        "zero rows keeps a named empty state"
    );

    update(&mut state, Msg::ModelsLoaded(vec![model("m1", "p")?]));
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "zzz".to_string(),
        },
    );
    let surface = state.overlays.top_surface().ok_or("models is open")?;
    assert_eq!(
        surface_rows(&state, surface),
        Rows::NoMatch("no matching models")
    );
    Ok(())
}

#[test]
fn the_palette_and_workflow_list_have_their_own_empty_states() -> Test {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Palette,
        },
    );
    update(&mut state, Msg::CommandsLoaded(Vec::new()));
    let surface = state.overlays.top_surface().ok_or("palette is open")?;
    let rows = surface_rows(&state, surface);
    assert!(
        rows.items().iter().any(|row| row.title == "/help"),
        "the client's own commands list without a server catalogue"
    );
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "zzzz".to_string(),
        },
    );
    let surface = state.overlays.top_surface().ok_or("palette is open")?;
    assert_eq!(
        surface_rows(&state, surface),
        Rows::NoMatch("no matching commands")
    );

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Workflows,
        },
    );
    let surface = state.overlays.top_surface().ok_or("workflows is open")?;
    assert_eq!(
        surface_rows(&state, surface),
        Rows::Loading,
        "the list read is in flight"
    );

    update(
        &mut state,
        Msg::WorkflowsLoaded {
            session_id: "ses_1".to_string(),
            runs: Vec::new(),
        },
    );
    let surface = state.overlays.top_surface().ok_or("workflows is open")?;
    assert_eq!(surface_rows(&state, surface), Rows::Empty("no workflows"));

    update(
        &mut state,
        Msg::WorkflowsLoaded {
            session_id: "ses_1".to_string(),
            runs: vec![workflow_run("run_1", "ses_1", "deliver", "running", 900.0)?],
        },
    );
    let surface = state.overlays.top_surface().ok_or("workflows is open")?;
    let rows = surface_rows(&state, surface);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows.items()[0].title, "deliver");
    assert_eq!(rows.items()[0].state, RowState::Running);
    Ok(())
}

#[test]
fn a_permission_arriving_mid_draft_leaves_the_draft_intact() -> Test {
    let mut state = ready();
    state.composer.set_draft("half written prompt");
    send_json(
        &mut state,
        "evt_permission_mid_draft",
        "permission.asked",
        1_200.0,
        json!({
            "id": "per_mid",
            "sessionID": "ses_1",
            "action": "shell",
            "resources": ["cargo test"]
        }),
    )?;
    assert_eq!(state.composer.draft(), "half written prompt");
    assert_eq!(
        state
            .requests
            .permission_for("ses_1")
            .map(|request| request.id.as_str()),
        Some("per_mid")
    );
    Ok(())
}

#[test]
fn permissions_queue_and_a_record_appears_only_after_the_answer() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".to_string(),
            requests: vec![
                permission("per_1", "ses_1", "shell", &["cargo test"])?,
                permission("per_2", "ses_1", "write", &["src/lib.rs"])?,
            ],
        },
    );
    assert!(
        state.blocks().is_empty(),
        "a waiting request writes nothing to the transcript"
    );

    let effects = update(
        &mut state,
        Msg::ReplyPermission {
            request_id: "per_1".to_string(),
            decision: PermissionReply::Once,
        },
    );
    assert_eq!(
        effects,
        vec![Effect::ReplyPermission {
            session_id: "ses_1".to_string(),
            request_id: "per_1".to_string(),
            decision: PermissionReply::Once,
        }]
    );
    assert_eq!(
        state
            .requests
            .permission_head()
            .map(|request| request.id.as_str()),
        Some("per_2"),
        "the second request is revealed without reordering"
    );
    assert!(record(&state, "allowed once shell cargo test"));

    let effects = update(
        &mut state,
        Msg::ReplyPermission {
            request_id: "per_2".to_string(),
            decision: PermissionReply::Reject,
        },
    );
    assert_eq!(
        effects,
        vec![Effect::ReplyPermission {
            session_id: "ses_1".to_string(),
            request_id: "per_2".to_string(),
            decision: PermissionReply::Reject,
        }]
    );
    assert!(state.requests.permission_head().is_none());
    assert!(record(&state, "rejected write src/lib.rs"));
    Ok(())
}

#[test]
fn subagent_permission_answers_do_not_enter_the_transcript() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_child".to_string(),
            requests: vec![permission(
                "per_child",
                "ses_child",
                "shell",
                &["secret command"],
            )?],
        },
    );
    let effects = update(
        &mut state,
        Msg::ReplyPermission {
            request_id: "per_child".to_string(),
            decision: PermissionReply::Once,
        },
    );
    assert!(matches!(
        effects.as_slice(),
        [Effect::ReplyPermission { .. }]
    ));
    assert!(state.transcript.blocks("ses_child", false).is_empty());
    Ok(())
}

#[test]
fn a_form_rejects_an_empty_required_field_then_answers() -> Test {
    let mut state = ready();
    let pending = form(
        "frm_1",
        "ses_1",
        "Name the release",
        required_string("name", true),
    )?;
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![pending],
        },
    );

    let effects = update(
        &mut state,
        Msg::ReplyForm {
            form_id: "frm_1".to_string(),
        },
    );
    assert!(effects.is_empty(), "invalid answers are never sent");
    assert_eq!(
        state
            .requests
            .form_input("frm_1")
            .and_then(|input| input.error()),
        Some("name is required")
    );
    assert_eq!(
        state.requests.form_head().map(|form| form.id.as_str()),
        Some("frm_1")
    );

    for value in "v1".chars() {
        state.requests.insert_form("frm_1", value);
    }
    let effects = update(
        &mut state,
        Msg::ReplyForm {
            form_id: "frm_1".to_string(),
        },
    );
    let [Effect::ReplyForm { answer, .. }] = effects.as_slice() else {
        return Err("a valid form produces one reply".into());
    };
    assert_eq!(
        answer.get("name"),
        Some(&FormValue::String("v1".to_string()))
    );
    assert!(state.requests.form_head().is_none());
    assert!(record(&state, "answered Name the release"));
    Ok(())
}

#[test]
fn a_custom_answer_starts_empty_and_enter_takes_the_highlighted_option() -> Test {
    let pending = || {
        form(
            "frm_custom",
            "ses_1",
            "Choose or type",
            json!({
                "type": "string",
                "key": "answer",
                "title": "Answer",
                "required": true,
                "custom": true,
                "options": [{ "value": "preset", "label": "Preset" }]
            }),
        )
    };
    let reply = |state: &mut plasma_tui_core::AppState| {
        update(
            state,
            Msg::ReplyForm {
                form_id: "frm_custom".to_string(),
            },
        )
    };
    let mut state = ready();
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![pending()?],
        },
    );
    assert_eq!(
        state
            .requests
            .form_input("frm_custom")
            .and_then(|input| input.value("answer")),
        Some(""),
        "a custom field is not pre-filled with a preset"
    );
    let effects = reply(&mut state);
    let [Effect::ReplyForm { answer, .. }] = effects.as_slice() else {
        return Err("enter answers with the option the arrow points at".into());
    };
    assert_eq!(
        answer.get("answer"),
        Some(&FormValue::String("preset".to_string()))
    );

    let mut state = ready();
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![pending()?],
        },
    );
    for value in "typed".chars() {
        state.requests.insert_form("frm_custom", value);
    }
    let effects = reply(&mut state);
    let [Effect::ReplyForm { answer, .. }] = effects.as_slice() else {
        return Err("the custom answer submits".into());
    };
    assert_eq!(
        answer.get("answer"),
        Some(&FormValue::String("typed".to_string()))
    );
    Ok(())
}

#[test]
fn a_form_can_be_cancelled_with_a_record() -> Test {
    let mut state = ready();
    let pending = form(
        "frm_1",
        "ses_1",
        "Name the release",
        required_string("name", false),
    )?;
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![pending],
        },
    );
    let effects = update(
        &mut state,
        Msg::CancelForm {
            form_id: "frm_1".to_string(),
        },
    );
    assert_eq!(
        effects,
        vec![Effect::CancelForm {
            session_id: "ses_1".to_string(),
            form_id: "frm_1".to_string(),
        }]
    );
    assert!(record(&state, "cancelled Name the release"));
    Ok(())
}

#[test]
fn scrolling_the_request_zone_never_moves_the_answer_target() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".to_string(),
            requests: vec![
                permission("per_1", "ses_1", "shell", &["one"])?,
                permission("per_2", "ses_1", "shell", &["two"])?,
                permission("per_3", "ses_1", "shell", &["three"])?,
            ],
        },
    );
    update(
        &mut state,
        Msg::ScrollRequests {
            delta: 2,
            total_rows: 10,
        },
    );
    assert_eq!(state.requests.scroll(), 2);
    assert_eq!(
        state
            .requests
            .permission_head()
            .map(|request| request.id.as_str()),
        Some("per_1")
    );
    update(
        &mut state,
        Msg::ReplyPermission {
            request_id: "per_1".to_string(),
            decision: PermissionReply::Once,
        },
    );
    assert_eq!(state.requests.scroll(), 0, "a new head starts at the top");
    Ok(())
}

#[test]
fn a_hidden_session_keeps_streaming_and_keeps_its_draft() -> Test {
    let mut state = ready();
    send_json(
        &mut state,
        "evt_hidden_task",
        "task.updated",
        1_050.0,
        json!({
            "task": {
                "id": "tsk_2",
                "title": "explore",
                "parentID": "ses_1",
                "sessionID": "ses_2",
                "status": "running",
                "dependencies": [],
                "background": true,
                "time": { "created": 1_050.0, "updated": 1_050.0 }
            }
        }),
    )?;
    send_json(
        &mut state,
        "evt_hidden_step",
        "session.step.started",
        1_100.0,
        json!({
            "sessionID": "ses_2",
            "assistantMessageID": "msg_hidden",
            "agent": "explore",
            "model": { "id": "m", "providerID": "p" },
            "started": 1_100.0
        }),
    )?;
    send_json(
        &mut state,
        "evt_hidden_text_started",
        "session.text.started",
        1_150.0,
        json!({
            "sessionID": "ses_2",
            "assistantMessageID": "msg_hidden",
            "ordinal": 0
        }),
    )?;
    send_json(
        &mut state,
        "evt_hidden_text",
        "session.text.delta",
        1_200.0,
        json!({
            "sessionID": "ses_2",
            "assistantMessageID": "msg_hidden",
            "ordinal": 0,
            "delta": "hidden output"
        }),
    )?;
    send_json(
        &mut state,
        "evt_hidden_running",
        "session.execution.started",
        1_300.0,
        json!({ "sessionID": "ses_2" }),
    )?;
    assert!(state.sessions.is_running("ses_2"));
    let blocks = state.transcript.blocks("ses_2", true);
    assert!(
        blocks.iter().any(|block| matches!(
            &block.kind,
            plasma_tui_core::BlockKind::Text { text, .. } if text == "hidden output"
        )),
        "a hidden session's stream is retained"
    );

    state.composer.set_draft("draft for one");
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "");
    state.composer.set_draft("draft for two");

    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "draft for one");
    assert!(!state.transcript.blocks("ses_2", true).is_empty());
    Ok(())
}

#[test]
fn overlay_accept_switches_sessions_fills_the_palette_and_picks_a_model() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionsLoaded(vec![
            session_info("ses_1", None, "one", 1_000.0, 0.0)?,
            session_info("ses_2", None, "two", 2_000.0, 0.0)?,
        ]),
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Sessions,
        },
    );
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(
        state.active_session(),
        Some("ses_2"),
        "the newest session is selected first"
    );
    assert!(state.overlays.is_empty());

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Palette,
        },
    );
    update(
        &mut state,
        Msg::CommandsLoaded(vec![serde_json::from_value(
            json!({ "name": "deploy", "description": "ship" }),
        )?]),
    );
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "/deploy ");
    assert!(state.overlays.is_empty());

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    update(&mut state, Msg::ModelsLoaded(vec![model("m1", "p")?]));
    let effects = update(&mut state, Msg::OverlayAccept);
    let [
        Effect::SwitchModel { model, session_id },
        Effect::PersistModel(slug),
    ] = effects.as_slice()
    else {
        return Err("picking a model switches it and remembers it".into());
    };
    assert_eq!(session_id, "ses_2");
    assert_eq!(model.id, "m1");
    assert_eq!(model.provider_id, "p");
    assert_eq!(slug, "p/m1");
    assert!(state.overlays.is_empty());
    Ok(())
}

#[test]
fn switching_to_an_unloaded_session_refetches_it() -> Test {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_9".to_string(),
        },
    );
    assert_eq!(state.active_session(), Some("ses_9"));
    assert_eq!(
        state
            .sessions
            .status("ses_9")
            .unwrap_or(SessionStatus::Idle),
        SessionStatus::Idle
    );
    assert!(state.transcript.has_session("ses_9"));
    Ok(())
}

fn record(state: &AppState, expected: &str) -> bool {
    state.blocks().iter().any(|block| {
        matches!(&block.kind, plasma_tui_core::BlockKind::Notice { text } if text == expected)
    })
}
