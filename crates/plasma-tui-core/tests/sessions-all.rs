//! The session switcher across directories, the location following the
//! active session, and the model picker a rejected prompt opens.

mod common;

use common::{Test, model, ready, submitted};
use plasma_protocol::SessionInfo;
use plasma_tui_core::{Effect, Msg, Overlay, parse_model_slug, update};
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
    let rows = plasma_tui_core::overlay::rows(&state, Overlay::Sessions, "")
        .items()
        .to_vec();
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
    let rows = plasma_tui_core::overlay::rows(&state, Overlay::Sessions, "")
        .items()
        .to_vec();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "ses_a");
    update(&mut state, Msg::SessionsScope);
    assert_eq!(
        plasma_tui_core::overlay::rows(&state, Overlay::Sessions, "")
            .items()
            .len(),
        3
    );
    Ok(())
}

#[test]
fn r_opens_and_retries_the_selected_session() -> Test {
    let mut state = loaded()?;
    state
        .overlays
        .surface_mut(Overlay::Sessions)
        .ok_or("open")?
        .move_selection(1, 3);
    let effects = update(&mut state, Msg::OverlayKey { key: 'r' });
    assert_eq!(state.active_session(), Some("ses_b"));
    assert_eq!(state.overlays.top(), None);
    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::RetryNow { session_id } if session_id == "ses_b")
        )
    );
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
    use plasma_protocol::InputIntent;

    for retyped in [false, true] {
        let mut state = no_model_state()?;
        state.composer.set_delivery(InputIntent::Queue);
        state
            .composer
            .attach_file("src/a.rs".into(), "/work/src/a.rs".into());
        let effects = submitted(&mut state, "hello @src/a.rs");
        let [
            Effect::AdmitPrompt {
                client_id,
                prompt_id,
                text,
                files,
                intent,
                ..
            },
        ] = effects.as_slice()
        else {
            return Err("expected admission".into());
        };
        assert_eq!(files.len(), 1);
        assert_eq!(*intent, InputIntent::Queue);
        update(
            &mut state,
            Msg::PromptRejected {
                client_id: client_id.clone(),
                reason: "no model selected: run /models, or set model in ~/.plasma/config.toml"
                    .to_string(),
            },
        );
        assert_eq!(state.overlays.top(), Some(Overlay::Models));
        assert!(state.model_retry.is_some());
        assert_eq!(
            state.notice.as_ref().map(|n| n.text.as_str()),
            Some("no model: /models")
        );

        let picked = update(&mut state, Msg::OverlayAccept);
        assert!(picked.iter().any(|e| matches!(e, Effect::SelectModel(_))));
        assert!(
            state.model_retry.is_some(),
            "the resend waits for the server"
        );

        assert_eq!(
            state.composer.draft_rollback("ses_1"),
            Some(prompt_id.as_str())
        );
        let fresh_draft = if retyped {
            state.composer.restore_snapshot(Default::default());
            state.composer.set_draft(text.as_str());
            state
                .composer
                .attach_file("src/a.rs".into(), "/work/src/a.rs".into());
            let draft = state
                .composer
                .clone()
                .submit("ses_1")
                .ok_or("fresh draft")?;
            assert_eq!((&draft.text, &draft.files), (text, files));
            assert_eq!(state.composer.draft_rollback("ses_1"), None);
            Some(state.composer.snapshot())
        } else {
            None
        };
        state.composer.set_delivery(InputIntent::Steer);

        let resent = update(
            &mut state,
            Msg::ModelSelectionSaved {
                session_id: Some("ses_1".into()),
                result: Ok(plasma_protocol::ModelSelection {
                    revision: 1,
                    model: parse_model_slug("chatgpt/gpt-x"),
                }),
            },
        );
        assert!(matches!(
            resent.as_slice(),
            [Effect::AdmitPrompt {
                text: resent_text, files: resent_files, intent: resent_intent,
                prompt_id: resent_id, session_id, ..
            }] if resent_text == text && resent_files == files && *resent_intent == InputIntent::Steer
                && resent_id != prompt_id && session_id == "ses_1"
        ));
        assert!(state.model_retry.is_none());
        assert_eq!(state.composer.draft_rollback("ses_1"), None);
        if let Some(draft) = fresh_draft {
            assert_eq!(state.composer.snapshot(), draft);
        } else {
            let snapshot = state.composer.snapshot();
            assert!(snapshot.is_empty());
            assert!(snapshot.picked.is_empty());
        }
    }
    Ok(())
}

#[test]
fn new_sessions_leave_model_resolution_to_the_server() -> Test {
    let mut state = plasma_tui_core::AppState {
        model_selection: Some(plasma_protocol::ModelSelection {
            revision: 1,
            model: parse_model_slug("chatgpt/gpt-x#high"),
        }),
        ..Default::default()
    };
    assert!(matches!(
        submitted(&mut state, "first prompt").as_slice(),
        [Effect::CreateSession { model: None, .. }]
    ));
    Ok(())
}

#[test]
fn session_tree_groups_children_and_active_attachments_before_resuming_them() -> Test {
    use plasma_tui_core::overlay::rows;

    let mut state = ready();
    let root = session_in("ses_root", "Root", 1000.0, "/work/a", false)?;
    let mut child = session_in("ses_child", "Child", 4000.0, "/work/a", false)?;
    child.parent_id = Some(root.id.clone());
    let mut resumed = session_in("ses_resumed", "Inherited", 3000.0, "/work/b", false)?;
    resumed.resumed_parent_id = Some(child.id.clone());
    let mut sibling = session_in("ses_sibling", "Sibling", 2000.0, "/work/a", false)?;
    sibling.parent_id = Some(root.id.clone());
    update(
        &mut state,
        Msg::SessionsLoaded(vec![root, child, resumed.clone(), sibling]),
    );

    let tree = rows(&state, Overlay::Sessions, "").items().to_vec();
    let layout: Vec<_> = tree
        .iter()
        .map(|r| (r.id.as_str(), r.branches.as_slice()))
        .collect();
    assert_eq!(
        layout,
        vec![
            ("ses_root", [].as_slice()),
            ("ses_child", [true].as_slice()),
            ("ses_resumed", [true, false].as_slice()),
            ("ses_sibling", [false].as_slice()),
        ]
    );
    assert!(tree[2].resumed && tree[2].subagent);
    let filtered = rows(&state, Overlay::Sessions, "inherited");
    assert_eq!(filtered.items().len(), 1);
    assert_eq!(filtered.items()[0].id, "ses_resumed");
    assert!(filtered.items()[0].branches.is_empty());

    resumed.resumed_parent_id = None;
    update(&mut state, Msg::SessionsLoaded(vec![resumed]));
    let detached = rows(&state, Overlay::Sessions, "").items().to_vec();
    assert_eq!(detached[0].id, "ses_resumed");
    assert!(!detached[0].resumed);
    Ok(())
}
