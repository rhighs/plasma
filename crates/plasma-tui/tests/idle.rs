mod common;

use plasma_tui::runtime::{draw_wait, tick_period, tick_redraws};
use plasma_tui_core::{Msg, update};
use std::time::Duration;

#[test]
fn a_stream_message_draws_at_once_and_a_burst_draws_once_per_gap() {
    assert_eq!(draw_wait(Duration::from_secs(1)), Duration::ZERO);
    assert!(draw_wait(Duration::ZERO) <= Duration::from_millis(16));
    let mut drawn = Duration::ZERO;
    let mut frames = 0;
    for ms in 1..=1000u64 {
        let now = Duration::from_millis(ms);
        if draw_wait(now - drawn).is_zero() {
            drawn = now;
            frames += 1;
        }
    }
    assert!(
        (60..=63).contains(&frames),
        "{frames} frames for 1000 deltas in 1 s"
    );
}

#[test]
fn an_idle_connected_client_schedules_no_render() -> Result<(), serde_json::Error> {
    let mut state = common::ready();
    let status = |kind: &str| -> Result<Msg, serde_json::Error> {
        Ok(Msg::Event(Box::new(serde_json::from_value(
            serde_json::json!({
                "id": format!("evt_{kind}"),
                "type": format!("session.{kind}"),
                "created": 2_100.0,
                "data": { "sessionID": "ses_1", "status": { "type": "busy" } }
            }),
        )?)))
    };
    update(&mut state, Msg::Tick { now: 2_000.0 });
    assert!(!tick_redraws(&state), "an idle session must not repaint");
    assert!(tick_period(false) >= Duration::from_millis(250));

    update(&mut state, status("status")?);
    assert!(tick_redraws(&state), "a running turn repaints its clock");
    assert_eq!(tick_period(true), Duration::from_millis(33));

    update(&mut state, status("idle")?);
    update(&mut state, Msg::Tick { now: 2_300.0 });
    assert!(!tick_redraws(&state), "idle again after session.idle");
    Ok(())
}
