mod common;

use common::{Test, load_messages, ready, user_message};
use plasma_tui_core::{Msg, Overlay, update};

#[test]
fn retained_search_is_literal_unicode_safe_and_does_not_change_the_draft() -> Test {
    let mut state = ready();
    load_messages(
        &mut state,
        "ses_1",
        vec![user_message(
            "message",
            "Straße İSTANBUL [literal] suffix",
            1.0,
        )?],
    );
    state.composer.set_draft("keep this draft");
    assert!(
        update(
            &mut state,
            Msg::PushOverlay {
                overlay: Overlay::Search
            }
        )
        .is_empty()
    );
    for query in ["straße", "İstanbul", "[literal]"] {
        update(
            &mut state,
            Msg::OverlayFilter {
                filter: query.into(),
            },
        );
        let search = state.search.as_ref().ok_or("search missing")?;
        assert_eq!(search.matches.len(), 1, "{query}");
        assert!(
            search
                .document()
                .ok_or("match missing")?
                .text
                .contains("suffix")
        );
    }
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: ".*".into(),
        },
    );
    assert!(
        state
            .search
            .as_ref()
            .ok_or("search missing")?
            .matches
            .is_empty()
    );
    update(&mut state, Msg::PopOverlay);
    assert_eq!(state.composer.draft(), "keep this draft");
    assert_eq!(state.active_session(), Some("ses_1"));
    Ok(())
}

#[test]
fn search_wraps_matches_and_stays_in_the_read_only_view() -> Test {
    let mut state = ready();
    load_messages(
        &mut state,
        "ses_1",
        vec![
            user_message("one", "needle one", 1.0)?,
            user_message("two", "needle two", 2.0)?,
        ],
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Search,
        },
    );
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "needle".into(),
        },
    );
    assert_eq!(
        state.search.as_ref().ok_or("search missing")?.matches.len(),
        2
    );
    update(&mut state, Msg::OverlayMove { delta: -1 });
    assert_eq!(state.search.as_ref().ok_or("search missing")?.selected, 1);
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(state.search.as_ref().ok_or("search missing")?.selected, 0);
    assert_eq!(state.overlays.top(), Some(Overlay::Search));
    assert!(state.composer.draft().is_empty());
    Ok(())
}
