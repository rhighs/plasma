mod common;

use common::{Test, model, ready, send_json};
use plasma_tui_core::{AppState, Effect, Msg, UsageLevel, update};
use serde_json::json;

fn default_model_session(state: &mut AppState) -> Test {
    let info = serde_json::from_value(json!({
        "id": "ses_1",
        "projectID": "proj_1",
        "agent": "build",
        "cost": 0.5,
        "tokens": { "input": 300000.0, "output": 40000.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
        "time": { "created": 900.0, "updated": 900.0 },
        "title": "runtime research",
        "location": { "directory": "/tmp/app" }
    }))?;
    update(state, Msg::SessionLoaded(Box::new(info)));
    update(
        state,
        Msg::ModelsLoaded(vec![model("deepseek-v3", "gateway")?]),
    );
    Ok(())
}

fn step(state: &mut AppState, id: &str, created: f64, input: f64, output: f64) -> Test {
    send_json(
        state,
        &format!("evt_{id}_started"),
        "session.step.started",
        created,
        json!({
            "sessionID": "ses_1",
            "assistantMessageID": id,
            "agent": "build",
            "model": { "id": "deepseek-v3", "providerID": "gateway" },
            "started": created
        }),
    )?;
    send_json(
        state,
        &format!("evt_{id}_ended"),
        "session.step.ended",
        created + 1.0,
        json!({
            "sessionID": "ses_1",
            "assistantMessageID": id,
            "finish": "stop",
            "cost": 0.01,
            "tokens": { "input": input, "output": output, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } }
        }),
    )?;
    Ok(())
}

#[test]
fn an_unconfigured_location_has_no_model_and_never_guesses() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::ModelsLoaded(vec![model("deepseek-flash", "gateway")?]),
    );
    let footer = state.footer();
    assert_eq!(footer.model, None);
    assert!(footer.no_model);
    Ok(())
}

#[test]
fn context_is_the_newest_step_against_the_step_models_window() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    step(&mut state, "msg_a", 1000.0, 20_000.0, 1_000.0)?;
    step(&mut state, "msg_b", 1010.0, 140_000.0, 2_000.0)?;

    let footer = state.footer();
    assert_eq!(footer.model.as_deref(), Some("gateway/deepseek-v3"));
    assert_eq!(footer.context.window, Some(200_000));
    assert_eq!(footer.context.used, 142_000);
    let percent = footer.context.percent().ok_or("a known window")?;
    assert!((percent - 71.0).abs() < 1e-9, "{percent}");
    assert_eq!(footer.context.level(), UsageLevel::Warning);
    assert_eq!(footer.input, 300_000 + 160_000);
    assert_eq!(footer.output, 40_000 + 3_000);
    Ok(())
}

#[test]
fn a_summary_usage_update_fetches_the_active_sessions_cost() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    let effects = send_json(
        &mut state,
        "summary",
        "session.usage.updated",
        1001.0,
        json!({"sessionID":"ses_1"}),
    )?;
    assert!(
        matches!(effects.as_slice(), [Effect::FetchSession { session_id }] if session_id == "ses_1")
    );
    Ok(())
}

#[test]
fn a_retried_step_bills_all_attempts_but_only_uses_the_final_context() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    let tokens = |input, output| json!({"input":input,"output":output,"reasoning":0,"cache":{"read":0,"write":0}});
    send_json(
        &mut state,
        "started",
        "session.step.started",
        1000.0,
        json!({
            "sessionID":"ses_1","assistantMessageID":"msg","model":{"id":"deepseek-v3","providerID":"gateway"},"started":1000
        }),
    )?;
    send_json(
        &mut state,
        "ended",
        "session.step.ended",
        1001.0,
        json!({
            "sessionID":"ses_1","assistantMessageID":"msg","finish":"stop","cost":0.01,
            "tokens":tokens(20,7),"billedTokens":tokens(30,12)
        }),
    )?;
    let footer = state.footer();
    assert_eq!(footer.context.used, 27);
    assert_eq!(footer.input, 300_030);
    assert_eq!(footer.output, 40_012);
    Ok(())
}

#[test]
fn footer_shows_only_the_model_whatever_the_session_agent() -> Test {
    let mut state = ready();
    let parent = common::session_info("parent", None, "parent", 1.0, 0.0)?;
    let mut child = common::session_info("child", Some("parent"), "child", 2.0, 0.0)?;
    child.agent = Some("researcher".to_string());
    update(&mut state, Msg::SessionLoaded(Box::new(parent)));
    update(&mut state, Msg::SessionLoaded(Box::new(child)));
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "child".to_string(),
        },
    );
    assert_eq!(state.footer().model.as_deref(), Some("p/m"));
    Ok(())
}

#[test]
fn scrolling_up_pins_the_view_and_follow_returns_to_the_tail() {
    let mut state = ready();
    state.scroll.measure(100, 20);
    assert!(state.scroll.following());

    update(&mut state, Msg::ScrollTranscript { delta: -10 });
    assert_eq!(state.scroll.offset(), 10);
    assert!(!state.scroll.following());

    state.scroll.measure(105, 20);
    assert_eq!(state.scroll.offset(), 15);

    update(&mut state, Msg::ScrollTranscript { delta: -1_000 });
    assert_eq!(state.scroll.offset(), 85);
    update(&mut state, Msg::ScrollTranscript { delta: 1_000 });
    assert!(state.scroll.following());

    update(&mut state, Msg::ScrollTranscript { delta: -5 });
    update(&mut state, Msg::FollowTranscript);
    assert!(state.scroll.following());

    state.scroll.measure(130, 20);
    assert!(state.scroll.following());
}

fn goal_event(state: &mut AppState, sid: &str, goal: serde_json::Value) -> Test {
    send_json(
        state,
        &format!("evt_goal_{}", goal),
        "session.updated",
        10.0,
        json!({ "sessionID": sid, "metadata": { "goal": goal } }),
    )?;
    Ok(())
}

#[test]
fn the_footer_follows_the_goal_through_its_whole_life() -> Test {
    use plasma_tui_core::goal::GoalState;
    let mut state = ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(common::session_info("ses_1", None, "", 1.0, 0.0)?)),
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".into(),
        },
    );
    assert_eq!(state.footer().goal, None);

    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "make a.txt  contain\nhello", "status": "active" }),
    )?;
    let goal = state.footer().goal.ok_or("active goal")?;
    assert_eq!(
        (goal.state, goal.used, goal.text.as_str(), goal.reason),
        (GoalState::Active, 0, "make a.txt contain hello", None)
    );

    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "g", "status": "paused", "reason": "25 continuations used", "loop": { "n": 25, "idle": 0 } }),
    )?;
    let goal = state.footer().goal.ok_or("paused")?;
    assert_eq!(goal.state, GoalState::Paused);
    assert_eq!(goal.reason.as_deref(), Some("25 continuations used"));

    send_json(
        &mut state,
        "evt_goal_cleared",
        "session.updated",
        11.0,
        json!({ "sessionID": "ses_1", "metadata": {} }),
    )?;
    assert_eq!(state.footer().goal, None);
    Ok(())
}

#[test]
fn session_reads_do_not_replace_newer_goal_events() -> Test {
    let mut state = ready();
    let mut old = common::session_info("ses_1", None, "old", 9.0, 0.0)?;
    old.metadata = Some(json!({ "goal": { "text": "old", "status": "active" } }));
    update(&mut state, Msg::SessionLoaded(Box::new(old.clone())));
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".into(),
        },
    );
    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "new", "status": "paused" }),
    )?;

    old.title = Some("refreshed".into());
    update(&mut state, Msg::SessionLoaded(Box::new(old.clone())));
    assert_eq!(state.footer().goal.ok_or("goal")?.text, "new");
    assert_eq!(
        state.sessions.get("ses_1").and_then(|s| s.title.as_deref()),
        Some("refreshed")
    );

    update(&mut state, Msg::SessionsLoaded(vec![old.clone()]));
    assert_eq!(state.footer().goal.ok_or("goal")?.text, "new");

    send_json(
        &mut state,
        "evt_clear",
        "session.updated",
        11.0,
        json!({ "sessionID": "ses_1", "metadata": {} }),
    )?;
    update(&mut state, Msg::SessionsLoaded(vec![old]));
    assert_eq!(state.footer().goal, None);
    Ok(())
}

#[test]
fn title_and_metadata_updates_leave_each_other_alone() -> Test {
    let mut state = ready();
    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "first", "status": "active" }),
    )?;
    send_json(
        &mut state,
        "evt_title",
        "session.updated",
        12.0,
        json!({ "sessionID": "ses_1", "title": "named" }),
    )?;
    assert_eq!(state.footer().goal.ok_or("goal")?.text, "first");

    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "second", "status": "active" }),
    )?;
    let session = state.sessions.get("ses_1").ok_or("session")?;
    assert_eq!(session.title.as_deref(), Some("named"));
    assert_eq!(session.updated, 12.0);
    assert_eq!(state.footer().goal.ok_or("goal")?.text, "second");
    Ok(())
}

#[test]
fn failed_optimistic_goal_edit_allows_an_equal_time_reload() -> Test {
    let mut state = ready();
    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "confirmed", "status": "active" }),
    )?;
    assert!(matches!(
        common::submitted(&mut state, "/goal optimistic").as_slice(),
        [Effect::UpdateSession { .. }]
    ));
    assert_eq!(
        state.footer().goal.ok_or("optimistic goal")?.text,
        "optimistic"
    );

    update(
        &mut state,
        Msg::ActionFailed {
            session_id: None,
            message: "PATCH failed".into(),
        },
    );
    let mut info = common::session_info("ses_1", None, "", 10.0, 0.0)?;
    info.metadata = Some(json!({ "goal": { "text": "confirmed", "status": "active" } }));
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    assert_eq!(
        state.footer().goal.ok_or("restored goal")?.text,
        "confirmed"
    );
    Ok(())
}

#[test]
fn equal_session_reads_keep_goal_events_and_newer_updates_apply() -> Test {
    let mut state = ready();
    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "event", "status": "active" }),
    )?;
    let mut info = common::session_info("ses_1", None, "refreshed", 10.0, 0.0)?;
    info.metadata = Some(json!({ "goal": { "text": "stale", "status": "active" } }));
    update(&mut state, Msg::SessionLoaded(Box::new(info.clone())));
    assert_eq!(state.footer().goal.ok_or("goal")?.text, "event");
    assert_eq!(
        state.sessions.get("ses_1").and_then(|s| s.title.as_deref()),
        Some("refreshed")
    );

    info.metadata = None;
    update(&mut state, Msg::SessionsLoaded(vec![info.clone()]));
    assert_eq!(state.footer().goal.ok_or("goal")?.text, "event");

    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "later event", "status": "paused" }),
    )?;
    assert_eq!(state.footer().goal.ok_or("goal")?.text, "later event");

    info.time.updated = 11.0;
    update(&mut state, Msg::SessionsLoaded(vec![info]));
    assert_eq!(state.footer().goal, None);
    Ok(())
}

#[test]
fn footer_shows_the_provider_picked_among_models_sharing_an_id() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: plasma_tui_core::Overlay::Models,
        },
    );
    update(
        &mut state,
        Msg::ModelsLoaded(vec![
            model("gpt-5.5", "openai")?,
            model("gpt-5.5", "gateway")?,
        ]),
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    let effects = update(&mut state, Msg::OverlayAccept);
    let [Effect::SelectModel(req)] = effects.as_slice() else {
        return Err("picking a model selects it".into());
    };
    update(
        &mut state,
        Msg::ModelSelectionSaved {
            session_id: req.session_id.clone(),
            result: Ok(plasma_protocol::ModelSelection {
                revision: 1,
                model: req.model.clone(),
            }),
        },
    );
    assert_eq!(state.footer().model.as_deref(), Some("gateway/gpt-5.5"));
    Ok(())
}
