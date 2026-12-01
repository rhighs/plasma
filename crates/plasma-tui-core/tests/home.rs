//! The home: its rows, the selection over them, what Enter opens and `/home`.

mod common;

use common::{Test, send_json};
use plasma_protocol::{SessionInfo, TaskInfo};
use plasma_tui_core::home::{self, Kind, PanelId, Target};
use plasma_tui_core::{AppState, ConnectionStatus, Effect, Msg, update};
use serde_json::json;

fn session_in(
    id: &str,
    title: &str,
    updated: f64,
    dir: &str,
) -> Result<SessionInfo, serde_json::Error> {
    serde_json::from_value(json!({
        "id": id,
        "projectID": "proj_1",
        "cost": 0.0,
        "tokens": { "input": 0.0, "output": 0.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
        "time": { "created": updated, "updated": updated },
        "title": title,
        "location": { "directory": dir },
    }))
}

fn task(
    id: &str,
    parent: &str,
    session: &str,
    title: &str,
    status: &str,
) -> Result<TaskInfo, serde_json::Error> {
    serde_json::from_value(json!({
        "id": id, "title": title, "parentID": parent, "sessionID": session,
        "status": status,
        "time": { "created": 9_000.0, "updated": 9_500.0, "started": 9_000.0 }
    }))
}

fn start() -> Result<AppState, Box<dyn std::error::Error>> {
    let mut state = AppState {
        home_on: true,
        ..AppState::default()
    };
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
        },
    );
    update(&mut state, Msg::Tick { now: 10_000.0 });
    update(
        &mut state,
        Msg::LocationLoaded(Box::new(serde_json::from_value(json!({
            "directory": "/work/a",
            "project": { "id": "prj_1", "directory": "/work/a", "canonical": "/work/a" }
        }))?)),
    );
    update(
        &mut state,
        Msg::SessionsLoaded(vec![
            session_in("ses_run", "fix the build", 9_000.0, "/work/a")?,
            session_in("ses_here", "tidy docs", 8_000.0, "/work/a")?,
            session_in("ses_far", "other repo", 9_500.0, "/work/b")?,
        ]),
    );
    let generation = state.active_fetch;
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: vec!["ses_run".to_string()],
            generation,
        },
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_run".to_string(),
            tasks: vec![task(
                "tsk_1",
                "ses_run",
                "ses_kid",
                "explore the tests",
                "running",
            )?],
        },
    );
    Ok(state)
}

fn selected(state: &AppState) -> Option<(PanelId, Target)> {
    state.home_selected().map(|s| (s.panel, s.target.clone()))
}

fn step(state: &mut AppState, delta: isize) {
    update(state, Msg::HomeMove { delta });
}

fn walk(state: &mut AppState, rows: usize) {
    for _ in 0..rows {
        step(state, 1);
    }
}

#[test]
fn a_fresh_client_shows_no_home_until_asked() {
    let mut state = AppState::default();
    assert!(!state.home_visible());
    assert!(!state.home_navigates());
    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert!(state.home_visible());
}

#[test]
fn an_empty_client_shows_the_home_with_nothing_selected() {
    let state = AppState {
        home_on: true,
        ..AppState::default()
    };
    let all = home::home(&state);
    assert!(state.home_visible());
    assert!(all.now.rows.is_empty() && all.recent.rows.is_empty());
    assert!(!state.home_navigates());
}

#[test]
fn the_panels_hold_what_runs_and_what_ran() -> Test {
    let state = start()?;
    let all = home::home(&state);
    let now: Vec<(Kind, &str, &str)> = all
        .now
        .rows
        .iter()
        .map(|i| (i.kind, i.name.as_str(), i.label.as_str()))
        .collect();
    assert_eq!(
        now,
        vec![
            (Kind::Session, "fix the build", "working"),
            (Kind::Task, "explore the tests", "working"),
        ]
    );
    assert_eq!(all.now.total, 2);
    let recent: Vec<&str> = all.recent.rows.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        recent,
        vec!["tidy docs", "other repo"],
        "this directory first, a running session not repeated"
    );
    Ok(())
}

#[test]
fn a_session_that_asks_says_it_needs_you_and_a_retry_says_retrying() -> Test {
    let mut state = start()?;
    state.requests.queue_form(common::form(
        "frm_1",
        "ses_run",
        "Question",
        json!({ "type": "string", "key": "q0", "title": "Proceed?" }),
    )?);
    let label = |state: &AppState| home::home(state).now.rows[0].label.clone();
    assert_eq!(label(&state), "needs you");
    state.requests.resolve_form("frm_1");
    send_json(
        &mut state,
        "evt_retry",
        "session.status",
        10_000.0,
        json!({ "sessionID": "ses_run", "status": { "type": "retry", "attempt": 2, "of": 8 } }),
    )?;
    let all = home::home(&state);
    assert_eq!(
        (all.now.rows[0].label.as_str(), all.now.rows[0].warn),
        ("retrying", true)
    );
    send_json(
        &mut state,
        "evt_busy",
        "session.status",
        10_100.0,
        json!({ "sessionID": "ses_run", "status": { "type": "busy" } }),
    )?;
    assert_eq!(label(&state), "working");
    Ok(())
}

#[test]
fn tab_and_the_arrows_walk_every_row_in_reading_order_and_wrap() -> Test {
    let mut state = start()?;
    assert_eq!(selected(&state), None);
    step(&mut state, 1);
    assert_eq!(
        selected(&state),
        Some((PanelId::Now, Target::Session("ses_run".into())))
    );
    let mut seen = Vec::new();
    for _ in 0..4 {
        step(&mut state, 1);
        seen.push(selected(&state));
    }
    assert_eq!(
        seen,
        vec![
            Some((PanelId::Now, Target::Session("ses_kid".into()))),
            Some((PanelId::Recent, Target::Session("ses_here".into()))),
            Some((PanelId::Recent, Target::Session("ses_far".into()))),
            Some((PanelId::Now, Target::Session("ses_run".into()))),
        ]
    );
    step(&mut state, -1);
    assert_eq!(
        selected(&state),
        Some((PanelId::Recent, Target::Session("ses_far".into())))
    );
    Ok(())
}

#[test]
fn the_first_backward_move_lands_on_the_last_row_and_escape_drops_the_selection() -> Test {
    let mut state = start()?;
    step(&mut state, -1);
    assert_eq!(
        selected(&state),
        Some((PanelId::Recent, Target::Session("ses_far".into())))
    );
    update(&mut state, Msg::HomeClear);
    assert_eq!(selected(&state), None);
    Ok(())
}

#[test]
fn typing_a_character_goes_to_the_composer_and_hides_the_selection() -> Test {
    let mut state = start()?;
    step(&mut state, 1);
    assert!(state.home_selected().is_some());
    state.composer.editor_mut().insert_char('h');
    assert_eq!(state.composer.draft(), "h");
    assert!(state.home_selected().is_none());
    assert!(!state.home_navigates());
    let before = state.home_sel.clone();
    step(&mut state, 1);
    assert_eq!(
        state.home_sel, before,
        "a move with a draft changes nothing"
    );
    state.composer.clear_draft();
    assert!(state.home_navigates());
    Ok(())
}

#[test]
fn enter_on_a_session_row_opens_it_and_the_home_gives_way() -> Test {
    let mut state = start()?;
    walk(&mut state, 3);
    assert_eq!(
        selected(&state),
        Some((PanelId::Recent, Target::Session("ses_here".into())))
    );
    let effects = update(&mut state, Msg::HomeOpen);
    assert_eq!(state.active_session(), Some("ses_here"));
    assert!(!state.home_visible());
    assert!(state.home_selected().is_none());
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::FetchSession { session_id } if session_id == "ses_here"))
    );
    Ok(())
}

#[test]
fn enter_on_a_task_row_opens_its_session() -> Test {
    let mut state = start()?;
    walk(&mut state, 2);
    update(&mut state, Msg::HomeOpen);
    assert_eq!(state.active_session(), Some("ses_kid"));
    Ok(())
}

#[test]
fn enter_without_a_selection_opens_nothing() -> Test {
    let mut state = start()?;
    assert!(update(&mut state, Msg::HomeOpen).is_empty());
    assert!(state.home_visible() && state.overlays.is_empty());
    Ok(())
}

#[test]
fn slash_home_leaves_the_session_and_reads_the_home_once() -> Test {
    let mut state = start()?;
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_here".into(),
        },
    );
    assert!(!state.home_visible());
    state.composer.set_draft("/home");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert!(state.home_visible());
    assert_eq!(state.active_session(), None);
    assert!(state.composer.draft().is_empty());
    assert!(state.home_sel.is_none());
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::FetchActive { .. }))
    );
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::CreateSession { .. }))
    );
    Ok(())
}

#[test]
fn a_prompt_on_the_home_starts_a_new_session() -> Test {
    let mut state = start()?;
    state.composer.set_draft("fix the flaky test");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert!(
        effects.iter().any(
            |e| matches!(e, Effect::CreateSession { text, .. } if text == "fix the flaky test")
        )
    );
    Ok(())
}

#[test]
fn escape_from_slash_home_returns_to_prior_session_or_welcome() -> Test {
    // 1. Entering /home from an active session and pressing Esc returns to that session.
    let mut state = start()?;
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_here".into(),
        },
    );
    assert_eq!(state.active_session(), Some("ses_here"));

    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert!(state.home_visible());
    assert_eq!(state.active_session(), None);

    let effects = update(&mut state, Msg::HomeClear);
    assert!(!state.home_visible());
    assert_eq!(state.active_session(), Some("ses_here"));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::FetchSession { session_id } if session_id == "ses_here"))
    );

    // 2. Entering /home with no active session and pressing Esc stays on welcome (no session).
    let mut empty = AppState::default();
    empty.composer.set_draft("/home");
    update(&mut empty, Msg::SubmitPrompt);
    assert!(empty.home_visible());
    assert_eq!(empty.active_session(), None);
    let effects = update(&mut empty, Msg::HomeClear);
    assert!(!empty.home_visible());
    assert_eq!(empty.active_session(), None);
    assert!(effects.is_empty());

    // 3. Running /new from /home clears home_return.
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_here".into(),
        },
    );
    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.home_return.as_deref(), Some("ses_here"));
    state.composer.set_draft("/new");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.home_return, None);
    assert_eq!(state.active_session(), None);
    update(&mut state, Msg::HomeClear);
    assert_eq!(state.active_session(), None);
    Ok(())
}

#[test]
fn composer_mutations_on_home_invalidate_home_return() -> Test {
    // 1. ses_1 -> /home -> set_draft("hello") -> /home -> Msg::HomeClear => active_session == None
    let mut state = start()?;
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_here".into(),
        },
    );
    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.home_return.as_deref(), Some("ses_here"));
    state.composer.set_draft("hello");
    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.home_return, None);
    update(&mut state, Msg::HomeClear);
    assert_eq!(state.active_session(), None);

    // 2. ses_1 -> /home -> set_draft("hello") -> clear_draft() -> Msg::HomeClear => active_session == None
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_here".into(),
        },
    );
    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.home_return.as_deref(), Some("ses_here"));
    state.composer.set_draft("hello");
    state.composer.clear_draft();
    update(&mut state, Msg::HomeClear);
    assert_eq!(state.active_session(), None);

    // 3. ses_1 -> /home -> editor_mut().toggle_shell() -> Msg::HomeClear => active_session == None
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_here".into(),
        },
    );
    state.composer.set_draft("/home");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.home_return.as_deref(), Some("ses_here"));
    state.composer.editor_mut().toggle_shell();
    update(&mut state, Msg::HomeClear);
    assert_eq!(state.active_session(), None);
    Ok(())
}

#[test]
fn child_pending_requests_aggregate_onto_their_parent_in_now_panel() -> Test {
    let mut state = start()?;
    let child = |id: &str, parent: &str| -> Result<SessionInfo, serde_json::Error> {
        serde_json::from_value(json!({
            "id": id,
            "parentID": parent,
            "projectID": "proj_1",
            "cost": 0.0,
            "tokens": { "input": 0.0, "output": 0.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
            "time": { "created": 9_000.0, "updated": 9_100.0 },
            "title": id,
            "location": { "directory": "/work/a" },
        }))
    };
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(child("ses_c1", "ses_here")?)),
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(child("ses_c2", "ses_here")?)),
    );
    state.requests.queue_form(common::form(
        "f1",
        "ses_c1",
        "confirm",
        common::required_string("answer", true),
    )?);
    state.requests.queue_form(common::form(
        "f2",
        "ses_c2",
        "confirm",
        common::required_string("answer", true),
    )?);

    let all = home::home(&state);
    let parent_row = all
        .now
        .rows
        .iter()
        .find(|row| row.target == Some(Target::Session("ses_here".into())))
        .ok_or("idle parent with asking children appears in Now")?;
    assert_eq!(parent_row.label, "needs you");
    assert!(
        !all.recent
            .rows
            .iter()
            .any(|row| row.target == Some(Target::Session("ses_here".into()))),
        "asking parent is not duplicated in Recent"
    );
    Ok(())
}
