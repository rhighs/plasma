mod common;

use common::{ready, user_message};
use plasma_tui_core::{Effect, Msg, update};

fn loaded() -> Result<plasma_tui_core::AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "s1".into(),
        },
    );
    update(
        &mut state,
        Msg::MessagesLoaded {
            session_id: "s1".into(),
            messages: (3..=plasma_tui_core::MESSAGE_WINDOW * 2 + 2)
                .map(|i| user_message(&format!("m{i}"), "text", i as f64))
                .collect::<Result<Vec<_>, _>>()?,
            cursor: Some("m3".into()),
            generation: u64::MAX,
        },
    );
    Ok(state)
}

#[test]
fn paging_is_single_flight_and_holds_the_loaded_range_until_follow()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = loaded()?;
    let effects = update(&mut state, Msg::LoadOlder);
    assert!(
        matches!(&effects[..], [Effect::FetchMessages { cursor: Some(cursor), .. }] if cursor == "m3")
    );
    assert!(update(&mut state, Msg::LoadOlder).is_empty());
    update(
        &mut state,
        Msg::OlderMessagesLoaded {
            session_id: "s1".into(),
            messages: vec![
                user_message("m1", "one", 1.0)?,
                user_message("m2", "two", 2.0)?,
                user_message("m3", "three", 3.0)?,
            ],
            cursor: Some("m1".into()),
        },
    );
    let ids: Vec<_> = state
        .transcript
        .messages("s1")
        .iter()
        .map(|m| m.id.as_str())
        .collect();
    assert_eq!(&ids[..4], ["m1", "m2", "m3", "m4"]);
    assert_eq!(ids.len(), plasma_tui_core::MESSAGE_WINDOW * 2 + 2);
    assert!(state.history_prepended);
    assert!(
        matches!(&update(&mut state, Msg::LoadOlder)[..], [Effect::FetchMessages { cursor: Some(cursor), .. }] if cursor == "m1")
    );
    update(&mut state, Msg::FollowTranscript);
    assert_eq!(
        state.transcript.messages("s1").len(),
        plasma_tui_core::MESSAGE_WINDOW
    );
    assert!(state.history_holds.is_empty());
    assert!(state.older_fetches.is_empty());
    Ok(())
}

#[test]
fn submitting_a_prompt_releases_the_history_holds() -> Result<(), Box<dyn std::error::Error>> {
    let mut state = loaded()?;
    update(&mut state, Msg::LoadOlder);
    update(
        &mut state,
        Msg::OlderMessagesLoaded {
            session_id: "s1".into(),
            messages: vec![user_message("m2", "two", 2.0)?],
            cursor: Some("m2".into()),
        },
    );
    assert!(state.transcript.holds("s1") > 0);
    state.composer.set_draft("next");
    update(&mut state, Msg::SubmitPrompt);
    assert!(state.history_holds.is_empty());
    assert!(state.older_fetches.is_empty());
    assert!(!state.history_prepended);
    assert_eq!(state.transcript.holds("s1"), 0);
    Ok(())
}

#[test]
fn failed_history_can_be_retried_and_late_pages_after_switch_are_ignored()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = loaded()?;
    update(&mut state, Msg::LoadOlder);
    update(
        &mut state,
        Msg::OlderMessagesFailed {
            session_id: "s1".into(),
            message: "offline".into(),
        },
    );
    assert!(state.transcript.messages("s1").iter().any(|m| matches!(&m.kind, plasma_tui_core::transcript::MessageKind::Notice { text } if text.contains("history: offline"))));
    assert_eq!(update(&mut state, Msg::LoadOlder).len(), 1);
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "s2".into(),
        },
    );
    update(
        &mut state,
        Msg::OlderMessagesLoaded {
            session_id: "s1".into(),
            messages: vec![user_message("m1", "one", 1.0)?],
            cursor: None,
        },
    );
    assert!(!state.transcript.messages("s1").iter().any(|m| m.id == "m1"));
    assert!(state.history_holds.is_empty());
    Ok(())
}

#[test]
fn prepend_preserves_the_visible_anchor_and_live_growth_still_pins_it() {
    let mut scroll = plasma_tui_core::scroll::TranscriptScroll::default();
    scroll.measure(100, 20);
    scroll.scroll(-80);
    assert!(scroll.at_top());
    scroll.measure_prepend(140, 20);
    assert_eq!(scroll.offset(), 80);
    assert_eq!(140 - scroll.offset() - 20, 40);
    scroll.measure(145, 20);
    assert_eq!(scroll.offset(), 85);
}
