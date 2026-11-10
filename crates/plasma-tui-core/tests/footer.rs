//! The footer facts and the fullscreen scroll position, through the reducer.

mod common;

use common::{Test, model, ready, send_json, submitted};
use plasma_tui_core::{AppState, Msg, UsageLevel, update};
use serde_json::json;

/// A session that runs on the configured default model: the summary names no
/// model, so the footer has to find it on the step.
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
        Msg::ModelsLoaded(vec![model("deepseek-v3", "varco")?]),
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
            "model": { "id": "deepseek-v3", "providerID": "varco" },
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
        Msg::ModelsLoaded(vec![model("deepseek-flash", "varco")?]),
    );
    let footer = state.footer();
    assert_eq!(footer.model, None);
    assert!(footer.no_model);
    Ok(())
}

#[test]
fn the_remembered_model_applies_without_a_config_model() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::ModelsLoaded(vec![model("deepseek-flash", "varco")?]),
    );
    state.preferred_model = plasma_tui_core::parse_model_slug("varco/deepseek-flash#medium");
    let footer = state.footer();
    assert_eq!(footer.model.as_deref(), Some("varco/deepseek-flash#medium"));
    assert!(!footer.no_model);
    Ok(())
}

#[test]
fn switching_the_model_updates_the_footer_at_once_and_a_default_effort_reads_default() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    let mut info = model("deepseek-flash", "varco")?;
    info.variants = serde_json::from_value(json!([
        { "id": "low" },
        { "id": "medium", "default": true }
    ]))?;
    update(&mut state, Msg::ModelsLoaded(vec![info]));
    state.sessions.set_model(
        "ses_1",
        plasma_tui_core::parse_model_slug("varco/deepseek-flash").ok_or("slug")?,
    );
    assert_eq!(
        state.footer().model.as_deref(),
        Some("build · varco/deepseek-flash#default (medium)")
    );
    state.sessions.set_model(
        "ses_1",
        plasma_tui_core::parse_model_slug("varco/deepseek-flash#high").ok_or("slug")?,
    );
    assert_eq!(
        state.footer().model.as_deref(),
        Some("build · varco/deepseek-flash#high")
    );
    Ok(())
}

#[test]
fn a_configured_model_is_shown() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::ModelsLoaded(vec![model("deepseek-flash", "varco")?]),
    );
    let entries: Vec<plasma_protocol::ConfigEntry> = serde_json::from_value(json!([{
        "type": "document",
        "path": "/home/operator/.config/plasma/plasma.json",
        "info": { "model": "anthropic/claude-sonnet-4-6" }
    }]))?;
    update(&mut state, Msg::ConfigLoaded(entries));
    assert_eq!(
        state.footer().model.as_deref(),
        Some("anthropic/claude-sonnet-4-6")
    );
    Ok(())
}

#[test]
fn context_is_the_newest_step_against_the_step_models_window() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    step(&mut state, "msg_a", 1000.0, 20_000.0, 1_000.0)?;
    step(&mut state, "msg_b", 1010.0, 140_000.0, 2_000.0)?;

    let footer = state.footer();
    assert_eq!(footer.model.as_deref(), Some("build · varco/deepseek-v3"));
    assert_eq!(footer.context.window, Some(200_000));
    // The newest step's prompt and output, not the session's cumulative spend.
    assert_eq!(footer.context.used, 142_000);
    let percent = footer.context.percent().ok_or("a known window")?;
    assert!((percent - 71.0).abs() < 1e-9, "{percent}");
    assert_eq!(footer.context.level(), UsageLevel::Warning);
    // The summary's totals plus the two streamed steps.
    assert_eq!(footer.input, 300_000 + 160_000);
    assert_eq!(footer.output, 40_000 + 3_000);
    Ok(())
}

#[test]
fn footer_keeps_the_parent_agent_when_viewing_a_child() -> Test {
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
    assert_eq!(state.footer().model.as_deref(), Some("build · p/m"));
    Ok(())
}

#[test]
fn context_levels_switch_above_seventy_and_ninety_percent() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    step(&mut state, "msg_a", 1000.0, 100_000.0, 0.0)?;
    assert_eq!(state.footer().context.level(), UsageLevel::Normal);
    step(&mut state, "msg_b", 1010.0, 181_000.0, 0.0)?;
    assert_eq!(state.footer().context.level(), UsageLevel::Critical);
    Ok(())
}

#[test]
fn an_unknown_window_keeps_the_absolute_count() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    update(&mut state, Msg::ModelsLoaded(Vec::new()));
    step(&mut state, "msg_a", 1000.0, 5_000.0, 100.0)?;
    let footer = state.footer();
    assert_eq!(footer.context.window, None);
    assert_eq!(footer.context.percent(), None);
    assert_eq!(footer.context.used, 5_100);
    Ok(())
}

#[test]
fn the_branch_comes_from_the_vcs_read() {
    let mut state = ready();
    update(
        &mut state,
        Msg::VcsLoaded {
            branch: Some("rust-tui".to_string()),
        },
    );
    assert_eq!(state.footer().branch.as_deref(), Some("rust-tui"));
}

#[test]
fn scrolling_up_pins_the_view_and_follow_returns_to_the_tail() {
    let mut state = ready();
    state.scroll.measure(100, 20);
    assert!(state.scroll.following());

    update(&mut state, Msg::ScrollTranscript { delta: -10 });
    assert_eq!(state.scroll.offset(), 10);
    assert!(!state.scroll.following());

    // New output below a scrolled view keeps the same rows in view.
    state.scroll.measure(105, 20);
    assert_eq!(state.scroll.offset(), 15);

    // The offset never passes the first row.
    update(&mut state, Msg::ScrollTranscript { delta: -1_000 });
    assert_eq!(state.scroll.offset(), 85);
    update(&mut state, Msg::ScrollTranscript { delta: 1_000 });
    assert!(state.scroll.following());

    update(&mut state, Msg::ScrollTranscript { delta: -5 });
    update(&mut state, Msg::FollowTranscript);
    assert!(state.scroll.following());

    // While following, new output keeps the view on the tail.
    state.scroll.measure(130, 20);
    assert!(state.scroll.following());
}

#[test]
fn submitting_follows_and_a_switch_resets_the_position() {
    let mut state = ready();
    state.scroll.measure(100, 20);
    update(&mut state, Msg::ScrollTranscript { delta: -10 });
    submitted(&mut state, "next question");
    assert!(state.scroll.following());

    update(&mut state, Msg::ScrollTranscript { delta: -10 });
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_string(),
        },
    );
    assert!(state.scroll.following());
}

fn session(
    id: &str,
    parent: Option<&str>,
    metadata: serde_json::Value,
) -> Result<plasma_protocol::SessionInfo, Box<dyn std::error::Error>> {
    let mut info = json!({
        "id": id,
        "parentID": parent,
        "projectID": "proj_1",
        "agent": "build",
        "model": { "id": "m", "providerID": "p" },
        "cost": 0.0,
        "tokens": { "input": 0.0, "output": 0.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
        "time": { "created": 1.0, "updated": 1.0 },
        "location": { "directory": "/tmp/app" }
    });
    info["metadata"] = metadata;
    Ok(serde_json::from_value(info)?)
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
        Msg::SessionLoaded(Box::new(session("ses_1", None, json!({}))?)),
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
        json!({ "text": "make a.txt contain hello", "status": "active", "loop": { "n": 3, "idle": 0 } }),
    )?;
    assert_eq!(state.footer().goal.ok_or("counted")?.used, 3);

    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "g", "status": "paused", "reason": "25 continuations used", "loop": { "n": 25, "idle": 0 } }),
    )?;
    let goal = state.footer().goal.ok_or("paused")?;
    assert_eq!(goal.state, GoalState::Paused);
    assert_eq!(goal.reason.as_deref(), Some("25 continuations used"));

    goal_event(
        &mut state,
        "ses_1",
        json!({ "text": "g", "status": "completed", "loop": { "n": 4, "idle": 0 } }),
    )?;
    let goal = state.footer().goal.ok_or("done")?;
    assert_eq!((goal.state, goal.reason), (GoalState::Done, None));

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
fn each_session_shows_its_own_goal_and_a_child_shows_none() -> Test {
    let mut state = ready();
    let active = json!({ "goal": { "text": "ship it", "status": "active" } });
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session("ses_1", None, active.clone())?)),
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session("ses_2", None, json!({}))?)),
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(session("ses_3", Some("ses_1"), active)?)),
    );

    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".into(),
        },
    );
    assert_eq!(state.footer().goal.ok_or("parent")?.text, "ship it");
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".into(),
        },
    );
    assert_eq!(state.footer().goal, None);
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_3".into(),
        },
    );
    assert_eq!(state.footer().goal, None);
    Ok(())
}

#[test]
fn a_goal_with_an_unknown_status_or_no_text_is_not_shown() {
    use plasma_tui_core::goal;
    assert_eq!(
        goal::footer(Some(&json!({ "goal": { "text": "t", "status": "weird" } }))),
        None
    );
    assert_eq!(
        goal::footer(Some(&json!({ "goal": { "status": "active" } }))),
        None
    );
    assert_eq!(goal::footer(None), None);
}

#[test]
fn the_server_compaction_buffer_marks_where_the_context_compacts() -> Test {
    let mut state = ready();
    default_model_session(&mut state)?;
    step(&mut state, "msg_1", 1000.0, 50_000.0, 100.0)?;
    assert_eq!(
        state.footer().context.free,
        None,
        "unknown until config.get"
    );

    let config = |info: serde_json::Value| -> Result<Msg, serde_json::Error> {
        Ok(Msg::ConfigLoaded(serde_json::from_value(json!([
            { "type": "document", "path": "/c.toml", "info": info }
        ]))?))
    };
    update(
        &mut state,
        config(json!({ "compaction": { "buffer": 33000 } }))?,
    );
    let ctx = state.footer().context;
    assert_eq!(ctx.free, Some(33_000));
    assert_eq!(ctx.compacts_at().map(f64::round), Some(84.0));

    update(
        &mut state,
        config(json!({ "compaction": { "buffer_percent": 20 } }))?,
    );
    let ctx = state.footer().context;
    assert_eq!(ctx.free, Some(40_000));
    assert_eq!(ctx.compacts_at().map(f64::round), Some(80.0));
    Ok(())
}
