//! Overlay stack, row states, the request zone and session switching.

mod common;

use common::{Test, form, model, permission, ready, required_string, send_json, session_info};
use plasma_protocol::{FormValue, PermissionReply};
use plasma_tui_core::{AppState, CatalogPart, Effect, Msg, Overlay, Rows, surface_rows, update};
use serde_json::json;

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
fn permissions_queue_and_a_record_appears_only_after_the_answer() -> Test {
    let mut state = ready();
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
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
            .permissions()
            .first()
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
    assert!(state.requests.permissions().is_empty());
    assert!(record(&state, "rejected write src/lib.rs"));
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
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::FormsLoaded {
            generation,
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
        state.requests.forms().first().map(|form| form.id.as_str()),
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
    assert!(state.requests.forms().is_empty());
    assert!(record(&state, "answered Name the release"));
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
    let [Effect::SelectModel(selection)] = effects.as_slice() else {
        return Err("picking a model updates the shared choice".into());
    };
    assert_eq!(selection.model, plasma_tui_core::parse_model_slug("p/m1"));
    assert!(state.overlays.is_empty());
    Ok(())
}

#[test]
fn picking_the_second_provider_of_a_shared_model_id_selects_that_provider() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    update(
        &mut state,
        Msg::ModelsLoaded(vec![
            model("gpt-5.5", "chatgpt")?,
            model("gpt-5.5", "varco")?,
        ]),
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    let effects = update(&mut state, Msg::OverlayAccept);
    let [Effect::SelectModel(selection)] = effects.as_slice() else {
        return Err("picking a model updates the shared choice".into());
    };
    assert_eq!(
        selection.model,
        plasma_tui_core::parse_model_slug("varco/gpt-5.5")
    );
    Ok(())
}

fn record(state: &AppState, expected: &str) -> bool {
    state.blocks().iter().any(|block| {
        matches!(&block.kind, plasma_tui_core::BlockKind::Notice { text } if text == expected)
    })
}

#[test]
fn pop_overlay_clears_secret_form_and_confirmation_state() {
    let mut state = ready();
    state.composer.set_draft("/connect opencode");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.overlays.top(), Some(Overlay::Form));
    for ch in "sk-secret".chars() {
        update(&mut state, Msg::FormInsert { value: ch });
    }
    state.manage.confirm = Some(plasma_tui_core::manage::Confirm::Mcp("srv".into()));
    assert!(state.manage.form.is_some());

    update(&mut state, Msg::PopOverlay);
    assert_eq!(state.overlays.top(), None);
    assert!(
        state.manage.form.is_none(),
        "popping Form drops entered secrets from memory"
    );
    assert!(state.manage.confirm.is_none());

    // Popping a non-form overlay also clears any pending confirmation.
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Mcp,
        },
    );
    state.manage.confirm = Some(plasma_tui_core::manage::Confirm::Mcp("srv".into()));
    update(&mut state, Msg::PopOverlay);
    assert!(state.manage.confirm.is_none());
}

#[test]
fn keys_omit_click_and_goal_overlay_scrolls_and_closes() -> Test {
    assert!(
        !plasma_tui_core::overlay::KEYS
            .iter()
            .any(|(_, chord, _)| *chord == "click"),
        "mouse click entry must not appear in KEYS"
    );
    let mut state = ready();
    assert!(
        !plasma_tui_core::help_rows(&state)
            .iter()
            .any(|row| row.id == "key:click")
    );

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Goal,
        },
    );
    assert_eq!(state.overlays.top_surface().map(|s| s.selected()), Some(0));
    update(&mut state, Msg::OverlayMove { delta: -5 });
    assert_eq!(
        state.overlays.top_surface().map(|s| s.selected()),
        Some(0),
        "scroll saturates at top"
    );
    update(&mut state, Msg::OverlayMove { delta: 4 });
    assert_eq!(
        state.overlays.top_surface().map(|s| s.selected()),
        Some(4),
        "wrapped goal text can scroll past line 0"
    );
    update(&mut state, Msg::OverlayMove { delta: 10 });
    assert_eq!(state.overlays.top_surface().map(|s| s.selected()), Some(14));
    update(&mut state, Msg::OverlayMove { delta: -6 });
    assert_eq!(state.overlays.top_surface().map(|s| s.selected()), Some(8));
    // Enter while scrolled down still dismisses the goal overlay.
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.overlays.top(), None);
    Ok(())
}

#[test]
fn overlay_accept_strips_escape_control_bidi_and_tag_chars_from_external_names() -> Test {
    let malicious = "de\x1b]8;;https://evil.test\x07\x1b[31mplo\u{202e}\u{e0041}\u{e007f}\x00\ny";
    let mut state = ready();
    let cmd: plasma_protocol::CommandInfo =
        serde_json::from_value(json!({ "name": malicious, "description": "cmd" }))?;
    update(&mut state, Msg::CommandsLoaded(vec![cmd]));

    // Palette
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Palette,
        },
    );
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "/deploy ");

    // Help (server command row)
    state.composer.clear_draft();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Help,
        },
    );
    let rows = plasma_tui_core::help_rows(&state);
    let idx = rows
        .iter()
        .position(|r| r.id == malicious)
        .ok_or("server command row in help")?;
    update(
        &mut state,
        Msg::OverlayMove {
            delta: idx as isize,
        },
    );
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "/deploy ");

    // Skills
    state.composer.clear_draft();
    let skill: plasma_protocol::SkillInfo = serde_json::from_value(json!({
        "id": "skill_1",
        "name": malicious,
        "path": "/tmp/skill.md",
        "userInvocable": true
    }))?;
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Skills,
        },
    );
    update(&mut state, Msg::SkillsLoaded(vec![skill]));
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.composer.draft(), "/deploy ");
    Ok(())
}
