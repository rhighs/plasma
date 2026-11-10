//! Adding, editing, deleting and importing MCP and ACLP servers from their lists.

mod common;

use common::{Test, ready};
use plasma_protocol::{McpCandidate, McpConfig, McpImported};
use plasma_tui_core::manage::{McpSave, Secret};
use plasma_tui_core::{AppState, Effect, Msg, Overlay, update};
use serde_json::json;

const FAKE: &str = "fake-secret-77";

fn open(state: &mut AppState, overlay: Overlay, servers: serde_json::Value) -> Test {
    update(state, Msg::PushOverlay { overlay });
    match overlay {
        Overlay::Mcp => {
            update(state, Msg::McpLoaded(serde_json::from_value(servers)?));
        }
        _ => {
            update(state, Msg::AclpLoaded(serde_json::from_value(servers)?));
        }
    }
    Ok(())
}

fn key(state: &mut AppState, c: char) -> Vec<Effect> {
    update(state, Msg::OverlayKey { key: c })
}

fn type_in(state: &mut AppState, text: &str) {
    for value in text.chars() {
        update(state, Msg::FormInsert { value });
    }
}

fn next(state: &mut AppState) -> Vec<Effect> {
    update(state, Msg::OverlayAccept)
}

fn rows(state: &AppState) -> Vec<(String, Option<String>)> {
    let Some(s) = state.overlays.top_surface() else {
        return Vec::new();
    };
    plasma_tui_core::surface_rows(state, s)
        .items()
        .iter()
        .map(|r| (r.title.clone(), r.detail.clone()))
        .collect()
}

fn cand(id: &str, skip: bool) -> McpCandidate {
    let (source, name) = id.split_once(':').unwrap_or(("", id));
    McpCandidate {
        id: id.into(),
        source: source.into(),
        name: name.into(),
        note: skip.then(|| "already configured".to_owned()),
        skip,
    }
}

#[test]
fn an_empty_mcp_list_offers_add_import_and_endurance_when_it_is_there() -> Test {
    let mut state = ready();
    open(&mut state, Overlay::Mcp, json!([]))?;
    let r = rows(&state);
    assert!(r[0].0.contains("add") && r[1].0.contains("import"), "{r:?}");
    assert_eq!(r.len(), 2);
    update(
        &mut state,
        Msg::McpCandidates(vec![cand("endurance:endurance", false)]),
    );
    assert!(rows(&state).iter().any(|r| r.0.contains("Endurance")));
    update(&mut state, Msg::OverlayMove { delta: 2 });
    let fx = next(&mut state);
    assert_eq!(
        fx,
        [Effect::ImportMcp {
            ids: vec!["endurance:endurance".into()]
        }]
    );
    Ok(())
}

#[test]
fn the_add_form_builds_one_save_and_never_prints_the_secret() -> Test {
    let mut state = ready();
    open(&mut state, Overlay::Mcp, json!([]))?;
    key(&mut state, 'a');
    assert_eq!(state.overlays.top(), Some(Overlay::Form));
    type_in(&mut state, "end");
    next(&mut state);
    next(&mut state);
    type_in(&mut state, "https://x.test/api/mcp");
    next(&mut state);
    type_in(&mut state, &format!("Authorization=Bearer {FAKE}"));
    let shown = format!("{:?}", rows(&state));
    assert!(!shown.contains(FAKE), "{shown}");
    assert!(shown.contains("Authorization="), "{shown}");
    let mut fx = Vec::new();
    for _ in 0..20 {
        fx = next(&mut state);
        if !fx.is_empty() {
            break;
        }
    }
    let [Effect::SaveMcp { save }] = fx.as_slice() else {
        return Err(format!("no save: {fx:?}").into());
    };
    assert_eq!(
        save,
        &McpSave {
            name: "end".into(),
            edit: false,
            layer: Some("global".into()),
            url: Some("https://x.test/api/mcp".into()),
            command: None,
            args: Vec::new(),
            env: Vec::new(),
            headers: vec![(
                "Authorization".into(),
                Some(Secret(format!("Bearer {FAKE}")))
            )],
        }
    );
    assert!(!format!("{fx:?}{state:?}").contains(FAKE));
    let summary = rows(&state).last().map(|r| r.0.clone()).unwrap_or_default();
    assert_eq!(summary, "will write [mcp.end] to ~/.plasma/config.toml");
    Ok(())
}

#[test]
fn a_refusal_keeps_the_form_and_a_save_closes_it() -> Test {
    let mut state = ready();
    open(&mut state, Overlay::Mcp, json!([]))?;
    key(&mut state, 'a');
    update(
        &mut state,
        Msg::ManageFailed {
            message: "url must start with http".into(),
        },
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Form));
    let r = rows(&state);
    assert_eq!(
        r.last().and_then(|r| r.1.clone()).as_deref(),
        Some("url must start with http")
    );
    type_in(&mut state, "x");
    assert_eq!(
        rows(&state).last().and_then(|r| r.1.clone()).as_deref(),
        Some("enter to confirm")
    );
    let fx = update(
        &mut state,
        Msg::McpSaved {
            name: "x".into(),
            edit: false,
        },
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Mcp));
    assert_eq!(fx, [Effect::FetchMcp]);
    Ok(())
}

#[test]
fn a_form_without_a_name_or_target_says_what_is_missing() -> Test {
    let mut state = ready();
    open(&mut state, Overlay::Mcp, json!([]))?;
    key(&mut state, 'a');
    update(&mut state, Msg::OverlayMove { delta: -1 });
    let fx = next(&mut state);
    assert!(fx.is_empty());
    assert_eq!(
        rows(&state).last().and_then(|r| r.1.clone()).as_deref(),
        Some("name is required")
    );
    Ok(())
}

#[test]
fn delete_asks_first_and_only_y_confirms() -> Test {
    let mut state = ready();
    let servers = json!([{ "name": "gh", "status": { "status": "connected" } }]);
    open(&mut state, Overlay::Mcp, servers.clone())?;
    assert!(key(&mut state, 'd').is_empty());
    assert!(key(&mut state, 'n').is_empty());
    assert!(key(&mut state, 'y').is_empty());
    key(&mut state, 'd');
    assert_eq!(
        key(&mut state, 'y'),
        [Effect::RemoveMcp { name: "gh".into() }]
    );
    key(&mut state, 'd');
    update(&mut state, Msg::PopOverlay);
    open(&mut state, Overlay::Mcp, servers)?;
    assert!(
        key(&mut state, 'y').is_empty(),
        "a closed question must not stay armed"
    );
    Ok(())
}

#[test]
fn edit_opens_the_form_filled_from_the_server_with_references_only() -> Test {
    let mut state = ready();
    open(
        &mut state,
        Overlay::Mcp,
        json!([{ "name": "gh", "status": { "status": "connected" } }]),
    )?;
    assert_eq!(
        key(&mut state, 'e'),
        [Effect::FetchMcpConfig { name: "gh".into() }]
    );
    let cfg: McpConfig = serde_json::from_value(json!({
        "name": "gh", "file": "/h/.plasma/config.toml", "url": "https://g.test/mcp",
        "args": [], "env": [], "tools": [],
        "headers": [{ "name": "Authorization", "ref": "${file:~/t}" }]
    }))?;
    update(&mut state, Msg::McpConfigLoaded(cfg));
    let r = rows(&state);
    assert!(
        r.iter()
            .any(|r| r.1.as_deref() == Some("Authorization=${file:~/t}")),
        "{r:?}"
    );
    let mut fx = Vec::new();
    for _ in 0..20 {
        fx = next(&mut state);
        if !fx.is_empty() {
            break;
        }
    }
    let [Effect::SaveMcp { save }] = fx.as_slice() else {
        return Err(format!("{fx:?}").into());
    };
    assert!(save.edit && save.layer.is_none() && save.name == "gh");
    Ok(())
}

#[test]
fn import_marks_servers_skips_known_ones_and_imports_the_marked() -> Test {
    let mut state = ready();
    open(&mut state, Overlay::Mcp, json!([]))?;
    let fx = key(&mut state, 'i');
    assert!(fx.contains(&Effect::FetchMcpCandidates));
    assert_eq!(state.overlays.top(), Some(Overlay::Import));
    update(
        &mut state,
        Msg::McpCandidates(vec![
            cand("codex:a", true),
            cand("codex:b", false),
            cand("claude:c", false),
        ]),
    );
    key(&mut state, ' ');
    assert!(
        state.manage.picks.is_empty(),
        "a skipped row cannot be marked"
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    key(&mut state, ' ');
    update(&mut state, Msg::OverlayMove { delta: 1 });
    key(&mut state, ' ');
    assert_eq!(
        next(&mut state),
        [Effect::ImportMcp {
            ids: vec!["claude:c".into(), "codex:b".into()]
        }]
    );
    let fx = update(
        &mut state,
        Msg::McpImported(vec![
            McpImported {
                id: "codex:b".into(),
                error: None,
            },
            McpImported {
                id: "claude:c".into(),
                error: Some("bad".into()),
            },
        ]),
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Mcp));
    assert!(fx.contains(&Effect::FetchMcp));
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|n| n.text.contains("imported 1") && n.text.contains("claude:c: bad"))
    );
    Ok(())
}

#[test]
fn the_aclp_list_adds_deletes_tests_toggles_and_shows_details() -> Test {
    let mut state = ready();
    let servers = json!([{
        "name": "style", "url": "http://h/a", "events": ["input.submitted"], "delivery": "request",
        "state": "enabled", "file": "/p/c.toml", "stats": null
    }]);
    open(&mut state, Overlay::Aclp, servers)?;
    assert_eq!(
        key(&mut state, 't'),
        [Effect::TestAclp {
            name: "style".into()
        }]
    );
    assert_eq!(
        key(&mut state, 'e'),
        [Effect::SetAclp {
            name: "style".into(),
            enabled: false
        }]
    );
    assert_eq!(
        key(&mut state, ' '),
        [Effect::SetAclp {
            name: "style".into(),
            enabled: false
        }]
    );
    assert!(next(&mut state).is_empty());
    key(&mut state, 'd');
    assert_eq!(
        key(&mut state, 'y'),
        [Effect::RemoveAclp {
            name: "style".into()
        }]
    );

    key(&mut state, 'a');
    type_in(&mut state, "audit");
    next(&mut state);
    type_in(&mut state, "https://a.test/events");
    next(&mut state);
    type_in(&mut state, " ");
    next(&mut state);
    type_in(&mut state, "input.submitted, tool.finished");
    next(&mut state);
    type_in(&mut state, "@file:~/aclp-token");
    let mut fx = Vec::new();
    for _ in 0..8 {
        fx = next(&mut state);
        if !fx.is_empty() {
            break;
        }
    }
    let [Effect::AddAclp { save }] = fx.as_slice() else {
        return Err(format!("{fx:?}").into());
    };
    assert_eq!(save.events, ["input.submitted", "tool.finished"]);
    assert_eq!(save.delivery, "notification");
    assert_eq!(save.token.as_deref(), Some("@file:~/aclp-token"));
    assert!(save.global);
    let fx = update(
        &mut state,
        Msg::AclpAdded {
            name: "audit".into(),
        },
    );
    assert_eq!(fx, [Effect::FetchAclp]);
    assert_eq!(state.overlays.top(), Some(Overlay::Aclp));
    Ok(())
}

#[test]
fn slash_arguments_open_the_form_the_import_and_remove() -> Test {
    let mut state = ready();
    for (text, top) in [
        ("/mcp add", Overlay::Form),
        ("/mcp import", Overlay::Import),
        ("/aclp add", Overlay::Form),
    ] {
        let mut s = state.clone();
        let fx = common::submitted(&mut s, text);
        let _ = fx;
        assert_eq!(s.overlays.top(), Some(top), "{text}");
    }
    let fx = common::submitted(&mut state, "/mcp remove gh");
    assert_eq!(fx, [Effect::RemoveMcp { name: "gh".into() }]);
    let fx = common::submitted(&mut state, "/aclp remove style");
    assert_eq!(
        fx,
        [Effect::RemoveAclp {
            name: "style".into()
        }]
    );
    Ok(())
}

#[test]
fn an_empty_aclp_list_offers_the_endurance_preset_when_it_is_there() -> Test {
    let mut state = ready();
    open(&mut state, Overlay::Aclp, json!([]))?;
    assert_eq!(rows(&state).len(), 1);
    update(
        &mut state,
        Msg::McpCandidates(vec![cand("endurance:endurance", false)]),
    );
    assert_eq!(rows(&state).len(), 2);
    update(&mut state, Msg::OverlayMove { delta: 1 });
    let fx = next(&mut state);
    let [Effect::AddAclp { save }] = fx.as_slice() else {
        return Err(format!("{fx:?}").into());
    };
    assert_eq!(save.preset.as_deref(), Some("endurance"));
    assert!(save.global && save.url.is_empty());
    Ok(())
}

#[test]
fn l_logs_in_and_x_logs_out_of_the_selected_server() -> Test {
    let mut state = ready();
    let servers = json!([{ "name": "gh", "status": { "status": "needs_auth", "error": "run `plasma mcp login gh`" } }]);
    open(&mut state, Overlay::Mcp, servers)?;
    assert_eq!(
        rows(&state)[0]
            .1
            .as_deref()
            .map(|d| d.starts_with("needs auth")),
        Some(true)
    );
    assert_eq!(
        key(&mut state, 'l'),
        [Effect::LoginMcp { name: "gh".into() }]
    );
    assert_eq!(
        key(&mut state, 'x'),
        [Effect::LogoutMcp { name: "gh".into() }]
    );
    assert_eq!(
        common::submitted(&mut state, "/mcp login gh"),
        [Effect::LoginMcp { name: "gh".into() }]
    );
    assert_eq!(
        common::submitted(&mut state, "/mcp logout gh"),
        [Effect::LogoutMcp { name: "gh".into() }]
    );
    Ok(())
}
