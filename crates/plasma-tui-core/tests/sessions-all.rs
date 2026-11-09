//! The session switcher across directories, the location following the
//! active session, and the model picker a rejected prompt opens.

mod common;

use common::{Test, model, ready, submitted};
use plasma_protocol::SessionInfo;
use plasma_tui_core::{Effect, Msg, Overlay, parse_model_slug, surface_rows, update};
use serde_json::json;

fn session_in(
    id: &str,
    title: &str,
    updated: f64,
    dir: &str,
    missing: bool,
) -> Result<SessionInfo, serde_json::Error> {
    serde_json::from_value(json!({
        "id": id,
        "projectID": "proj_1",
        "cost": 0.0,
        "tokens": { "input": 0.0, "output": 0.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
        "time": { "created": updated, "updated": updated },
        "title": title,
        "location": { "directory": dir },
        "missing": missing,
    }))
}

fn at(state: &mut plasma_tui_core::AppState, dir: &str) -> Test {
    let info = serde_json::from_value(json!({
        "directory": dir,
        "project": { "id": "prj_1", "directory": dir, "canonical": dir }
    }))?;
    update(state, Msg::LocationLoaded(Box::new(info)));
    Ok(())
}

fn loaded() -> Result<plasma_tui_core::AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    at(&mut state, "/work/a")?;
    update(
        &mut state,
        Msg::SessionsLoaded(vec![
            session_in("ses_a", "in a", 3_000.0, "/work/a", false)?,
            session_in("ses_b", "in b", 2_000.0, "/work/b", false)?,
            session_in("ses_gone", "gone", 1_000.0, "/work/gone", true)?,
        ]),
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Sessions,
        },
    );
    Ok(state)
}

#[test]
fn the_switcher_lists_every_directory_with_its_directory() -> Test {
    let state = loaded()?;
    let rows = plasma_tui_core::overlay::session_rows(&state);
    let seen: Vec<(&str, Option<&str>)> = rows
        .iter()
        .map(|row| (row.title.as_str(), row.detail.as_deref()))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("in a", Some("/work/a")),
            ("in b", Some("/work/b")),
            ("gone", Some("/work/gone (missing)")),
        ]
    );
    assert!(rows[2].missing && !rows[0].missing);
    Ok(())
}

#[test]
fn tab_limits_the_list_to_this_directory_and_back() -> Test {
    let mut state = loaded()?;
    update(&mut state, Msg::SessionsScope);
    let rows = plasma_tui_core::overlay::session_rows(&state);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "ses_a");
    update(&mut state, Msg::SessionsScope);
    assert_eq!(plasma_tui_core::overlay::session_rows(&state).len(), 3);
    Ok(())
}

#[test]
fn the_filter_matches_the_directory_text() -> Test {
    let mut state = loaded()?;
    state
        .overlays
        .surface_mut(Overlay::Sessions)
        .ok_or("the switcher is open")?
        .set_filter("work/b".to_string());
    let surface = state.overlays.top_surface().ok_or("open")?;
    let rows = surface_rows(&state, surface);
    assert_eq!(rows.items().len(), 1);
    assert_eq!(rows.items()[0].id, "ses_b");
    Ok(())
}

#[test]
fn a_session_whose_directory_is_gone_is_refused_with_one_notice() -> Test {
    let mut state = loaded()?;
    state
        .overlays
        .surface_mut(Overlay::Sessions)
        .ok_or("open")?
        .move_selection(2, 3);
    let effects = update(&mut state, Msg::OverlayAccept);
    assert!(effects.is_empty());
    assert_eq!(state.active_session(), Some("ses_1"));
    assert_eq!(state.overlays.top(), Some(Overlay::Sessions));
    let notice = state
        .notice
        .as_ref()
        .ok_or("a notice explains the refusal")?;
    assert!(notice.text.contains("no longer exists"), "{}", notice.text);
    Ok(())
}

#[test]
fn the_location_follows_the_session_in_another_directory() -> Test {
    let mut state = loaded()?;
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_b".to_string(),
        },
    );
    let info = session_in("ses_b", "in b", 2_000.0, "/work/b", false)?;
    assert_eq!(
        update(&mut state, Msg::SessionLoaded(Box::new(info.clone()))),
        vec![Effect::ChangeLocation {
            directory: "/work/b".to_string()
        }]
    );
    assert!(
        update(&mut state, Msg::SessionLoaded(Box::new(info))).is_empty(),
        "a directory already asked for is not asked again"
    );
    at(&mut state, "/work/b")?;
    let again = session_in("ses_b", "in b", 2_100.0, "/work/b", false)?;
    assert!(update(&mut state, Msg::SessionLoaded(Box::new(again))).is_empty());
    Ok(())
}

#[test]
fn cd_mid_session_moves_the_location_when_the_session_reports_it() -> Test {
    let mut state = loaded()?;
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_a".to_string(),
        },
    );
    let moved = submitted(&mut state, "/cd /work/c");
    assert_eq!(
        moved,
        vec![Effect::MoveSession {
            session_id: "ses_a".to_string(),
            directory: "/work/c".to_string(),
        }]
    );
    update(
        &mut state,
        Msg::SessionPatched {
            session_id: "ses_a".to_string(),
        },
    );
    let info = session_in("ses_a", "in a", 3_100.0, "/work/c", false)?;
    assert_eq!(
        update(&mut state, Msg::SessionLoaded(Box::new(info))),
        vec![Effect::ChangeLocation {
            directory: "/work/c".to_string()
        }]
    );
    Ok(())
}

fn no_model_state() -> Result<plasma_tui_core::AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    update(
        &mut state,
        Msg::ModelsLoaded(vec![model("gpt-x", "chatgpt")?]),
    );
    Ok(state)
}

#[test]
fn a_no_model_rejection_opens_the_picker_and_resends_after_the_pick() -> Test {
    let mut state = no_model_state()?;
    let effects = submitted(&mut state, "hello there");
    let Some(Effect::AdmitPrompt { client_id, .. }) = effects.first() else {
        return Err("the prompt is admitted".into());
    };
    let client_id = client_id.clone();
    update(
        &mut state,
        Msg::PromptRejected {
            client_id,
            reason: "no model selected: run /models, or set model in ~/.plasma/config.toml"
                .to_string(),
        },
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Models));
    assert!(state.model_retry.is_some());
    assert_eq!(
        state.notice.as_ref().map(|n| n.text.as_str()),
        Some("pick a model to send this prompt")
    );

    let picked = update(&mut state, Msg::OverlayAccept);
    assert!(
        picked
            .iter()
            .any(|e| matches!(e, Effect::SwitchModel { .. }))
    );
    assert!(picked.contains(&Effect::PersistModel("chatgpt/gpt-x".to_string())));
    assert!(
        state.model_retry.is_some(),
        "the resend waits for the server"
    );

    let resent = update(
        &mut state,
        Msg::ModelSwitched {
            session_id: "ses_1".to_string(),
        },
    );
    assert!(matches!(
        resent.as_slice(),
        [Effect::AdmitPrompt { text, .. }] if text == "hello there"
    ));
    assert!(state.model_retry.is_none());
    Ok(())
}

#[test]
fn without_a_connected_provider_the_rejection_says_how_to_connect() -> Test {
    let mut state = ready();
    update(&mut state, Msg::ModelsLoaded(Vec::new()));
    let effects = submitted(&mut state, "hello");
    let Some(Effect::AdmitPrompt { client_id, .. }) = effects.first() else {
        return Err("the prompt is admitted".into());
    };
    let client_id = client_id.clone();
    update(
        &mut state,
        Msg::PromptRejected {
            client_id,
            reason: "no model selected: run /models, or set model in ~/.plasma/config.toml"
                .to_string(),
        },
    );
    assert!(state.overlays.top().is_none());
    assert!(state.model_retry.is_none());
    let text = state
        .notice
        .as_ref()
        .map(|n| n.text.clone())
        .unwrap_or_default();
    assert!(text.contains("/connect chatgpt") && text.contains("/login <cell> <key>"));
    Ok(())
}

#[test]
fn a_picked_model_is_the_default_for_the_next_session() -> Test {
    let mut state = plasma_tui_core::AppState {
        preferred_model: parse_model_slug("chatgpt/gpt-x#high"),
        ..Default::default()
    };
    let effects = submitted(&mut state, "first prompt");
    let [Effect::CreateSession { model, .. }] = effects.as_slice() else {
        return Err("a session is created".into());
    };
    let model = model.as_ref().ok_or("the preferred model is sent")?;
    assert_eq!(
        (
            model.provider_id.as_str(),
            model.id.as_str(),
            model.variant.as_deref()
        ),
        ("chatgpt", "gpt-x", Some("high"))
    );
    assert_eq!(
        parse_model_slug("openrouter/a/b").map(|m| m.id),
        Some("a/b".to_string())
    );
    assert!(parse_model_slug("nonsense").is_none());
    Ok(())
}
