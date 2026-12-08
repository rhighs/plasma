mod common;

use common::{Test, ready};
use plasma_protocol::McpConfig;
use plasma_tui_core::manage::{McpSave, Secret};
use plasma_tui_core::{AppState, Effect, Msg, Overlay, update};
use serde_json::json;

const FAKE: &str = "fake-secret-77";

fn open(state: &mut AppState, overlay: Overlay, servers: serde_json::Value) -> Test {
    update(state, Msg::PushOverlay { overlay });
    update(state, Msg::McpLoaded(serde_json::from_value(servers)?));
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
    assert_eq!(summary, "[mcp.end] -> ~/.plasma/config.toml");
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
