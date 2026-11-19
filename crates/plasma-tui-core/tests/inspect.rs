use plasma_protocol::ContextBreakdown;
use plasma_tui_core::{AppState, Effect, Msg, Overlay, update};
use serde_json::json;

mod common;

type R = Result<(), Box<dyn std::error::Error>>;

fn context() -> Result<ContextBreakdown, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(json!({
        "limit": { "context": 10_000 },
        "total": 300,
        "estimated": true,
        "categories": [
            { "category": "files", "tokens": 0 },
            { "category": "instructions", "tokens": 100, "items": [
                { "label": "a", "tokens": 50 }, { "label": "b", "tokens": 50 }
            ] },
            { "category": "conversation", "tokens": 0 },
            { "category": "tool_definitions", "tokens": 200 }
        ]
    }))?)
}

fn loaded(state: &mut AppState) -> R {
    let effects = update(
        state,
        Msg::InspectContextLoaded {
            session_id: "ses_1".into(),
            result: Ok(context()?),
        },
    );
    assert!(effects.is_empty());
    Ok(())
}

#[test]
fn inspect_fetches_context_and_servers_while_context_command_is_unchanged() -> R {
    let mut state = common::ready();
    let effects = common::submitted(&mut state, "/inspect");
    assert!(
        matches!(effects.as_slice(), [Effect::FetchInspectContext { session_id }, Effect::FetchInspectTools { .. }, Effect::FetchMcp] if session_id == "ses_1")
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Inspect));
    assert!(state.inspect_context.is_none());
    loaded(&mut state)?;
    assert!(matches!(&state.inspect_context, Some((id, Ok(_))) if id == "ses_1"));
    update(&mut state, Msg::PopOverlay);
    let effects = common::submitted(&mut state, "/context");
    assert!(
        matches!(effects.as_slice(), [Effect::FetchContext { session_id }] if session_id == "ses_1")
    );
    let effects = common::submitted(&mut state, "/inspect");
    assert!(matches!(
        effects.as_slice(),
        [Effect::FetchInspectContext { .. }, Effect::FetchInspectTools { .. }, Effect::FetchMcp]
    ));
    assert!(state.inspect_context.is_none());
    Ok(())
}

#[test]
fn inspect_without_a_session_only_fetches_servers() {
    let mut state = AppState::default();
    let effects = common::submitted(&mut state, "/inspect");
    assert!(matches!(effects.as_slice(), [Effect::FetchMcp]));
    assert_eq!(state.overlays.top(), Some(Overlay::Inspect));
}

#[test]
fn inspect_has_four_tabs_and_selection_counts_only_nonempty_categories() -> R {
    let mut state = common::ready();
    common::submitted(&mut state, "/inspect");
    loaded(&mut state)?;
    for (delta, tab) in [(-1, 3), (1, 0), (1, 1)] {
        update(&mut state, Msg::OverlaySideways { delta });
        assert_eq!(
            state.overlays.top_surface().ok_or("inspect")?.inspect_tab(),
            tab
        );
    }
    for (delta, selected) in [(1, 1), (1, 0), (-1, 1)] {
        update(&mut state, Msg::OverlayMove { delta });
        assert_eq!(
            state.overlays.top_surface().ok_or("inspect")?.selected(),
            selected
        );
    }
    update(&mut state, Msg::OverlaySideways { delta: -1 });
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(state.overlays.top_surface().ok_or("inspect")?.selected(), 0);
    update(&mut state, Msg::OverlaySideways { delta: 1 });
    assert_eq!(state.overlays.top_surface().ok_or("inspect")?.selected(), 0);
    let mut empty = context()?;
    for category in &mut empty.categories {
        category.tokens = 0;
    }
    update(
        &mut state,
        Msg::InspectContextLoaded {
            session_id: "ses_1".into(),
            result: Ok(empty),
        },
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(state.overlays.top_surface().ok_or("inspect")?.selected(), 0);
    update(
        &mut state,
        Msg::InspectContextLoaded {
            session_id: "ses_1".into(),
            result: Err("offline".into()),
        },
    );
    update(&mut state, Msg::OverlayMove { delta: -1 });
    assert_eq!(state.overlays.top_surface().ok_or("inspect")?.selected(), 0);
    Ok(())
}

#[test]
fn stale_context_success_and_failure_do_not_replace_the_active_sessions_result() -> R {
    let mut state = common::ready();
    common::submitted(&mut state, "/inspect");
    loaded(&mut state)?;
    for result in [Ok(context()?), Err("stale error".into())] {
        let effects = update(
            &mut state,
            Msg::InspectContextLoaded {
                session_id: "ses_old".into(),
                result,
            },
        );
        assert!(effects.is_empty());
        assert!(
            matches!(&state.inspect_context, Some((id, Ok(context))) if id == "ses_1" && context.total == 300)
        );
    }
    update(
        &mut state,
        Msg::InspectContextLoaded {
            session_id: "ses_1".into(),
            result: Err("offline".into()),
        },
    );
    assert!(
        matches!(&state.inspect_context, Some((id, Err(error))) if id == "ses_1" && error == "offline")
    );
    let mut no_session = AppState::default();
    loaded(&mut no_session)?;
    assert!(no_session.inspect_context.is_none());
    Ok(())
}

#[test]
fn inspect_refresh_and_item_scroll_are_scoped_and_reset_on_navigation()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = common::ready();
    assert!(update(&mut state, Msg::InspectRefresh).is_empty());
    common::submitted(&mut state, "/inspect");
    update(&mut state, Msg::OverlaySideways { delta: 1 });
    update(
        &mut state,
        Msg::InspectContextLoaded {
            session_id: "ses_1".into(),
            result: Ok(context()?),
        },
    );
    update(&mut state, Msg::InspectScroll { delta: 10 });
    assert_eq!(
        state
            .overlays
            .top_surface()
            .map(|s| s.inspect_item_offset()),
        Some(1)
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(
        state
            .overlays
            .top_surface()
            .map(|s| s.inspect_item_offset()),
        Some(0)
    );
    let effects = update(&mut state, Msg::InspectRefresh);
    assert!(effects.iter().any(|effect| matches!(effect, Effect::FetchInspectContext { session_id } if session_id == "ses_1")));
    assert!(state.inspect_context.is_none());
    Ok(())
}
