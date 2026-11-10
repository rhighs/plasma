//! The `/stem` list: rows, keys, germination and opening a run.

mod common;

use common::{Test, ready};
use plasma_tui_core::{AppState, Effect, Msg, Overlay, update};
use serde_json::json;

fn open(state: &mut AppState, stems: serde_json::Value) -> Test {
    update(state, Msg::Tick { now: 1_000_000.0 });
    update(
        state,
        Msg::PushOverlay {
            overlay: Overlay::Stems,
        },
    );
    update(state, Msg::StemsLoaded(serde_json::from_value(stems)?));
    Ok(())
}

fn key(state: &mut AppState, c: char) -> Vec<Effect> {
    update(state, Msg::OverlayKey { key: c })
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

fn germinates(fx: &[Effect]) -> bool {
    matches!(
        fx,
        [Effect::CreateSession { text, agent: Some(a), .. }]
            if a == "stem" && text == "I want to create a stem."
    )
}

fn list() -> serde_json::Value {
    json!([
        { "name": "tidy", "description": "tidy up", "schedule": "0 3 * * *", "next": 1_300_000,
          "enabled": true, "dir": "/w", "file": "/h/tidy.md",
          "last": { "sessionID": "s-1", "started": 400_000, "trigger": "schedule", "status": "stop" } },
        { "name": "weekly", "enabled": false, "schedule": "0 9 * * 1", "dir": "/w", "file": "/h/weekly.md" },
        { "name": "nightly", "enabled": true, "dir": "/w", "file": "/h/nightly.md",
          "last": { "sessionID": "s-2", "started": 900_000, "trigger": "schedule", "status": "running",
                    "running": true } },
        { "name": "bad", "enabled": false, "dir": "", "file": "/h/bad.md", "error": "/h/bad.md: unknown key x" },
        { "name": "watcher", "enabled": true, "dir": "/w", "file": "/h/watcher.md",
          "triggers": ["watch src/**/*.rs", "git"] },
        { "name": "quiet", "enabled": true, "dir": "/w", "file": "/h/quiet.md",
          "last": { "started": 800_000, "trigger": "schedule", "status": "skipped", "reason": "check exited 1" } }
    ])
}

#[test]
fn an_empty_list_offers_germination_and_enter_starts_it() -> Test {
    let mut state = ready();
    open(&mut state, json!([]))?;
    assert_eq!(rows(&state)[0].0, "germinate a stem");
    let fx = update(&mut state, Msg::OverlayAccept);
    assert!(germinates(&fx), "{fx:?}");
    assert_ne!(state.overlays.top(), Some(Overlay::Stems));
    Ok(())
}

#[test]
fn rows_show_state_schedule_next_and_last_run() -> Test {
    let mut state = ready();
    open(&mut state, list())?;
    let r = rows(&state);
    let detail = |n: &str| {
        r.iter()
            .find(|x| x.0 == n)
            .and_then(|x| x.1.clone())
            .unwrap_or_default()
    };
    let tidy = detail("tidy");
    assert!(
        tidy.starts_with("ok")
            && tidy.contains("0 3 * * *")
            && tidy.contains("next in 5m")
            && tidy.contains("tidy up"),
        "{tidy}"
    );
    assert!(
        detail("weekly").starts_with("paused"),
        "{}",
        detail("weekly")
    );
    assert!(
        detail("nightly").starts_with("running"),
        "{}",
        detail("nightly")
    );
    assert!(
        detail("bad").starts_with("error") && detail("bad").contains("unknown key x"),
        "{}",
        detail("bad")
    );
    assert!(
        detail("quiet").starts_with("skipped by check"),
        "{}",
        detail("quiet")
    );
    let w = detail("watcher");
    assert!(
        w.contains("on watch src/**/*.rs, git") && !w.contains("manual"),
        "{w}"
    );
    Ok(())
}

#[test]
fn keys_run_pause_resume_delete_and_germinate() -> Test {
    let mut state = ready();
    open(&mut state, list())?;
    assert_eq!(
        key(&mut state, 'r'),
        [Effect::RunStem {
            name: "tidy".into()
        }]
    );
    assert_eq!(
        key(&mut state, 'p'),
        [Effect::SetStem {
            name: "tidy".into(),
            enabled: Some(false),
            model: None
        }]
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    assert_eq!(
        key(&mut state, 'p'),
        [Effect::SetStem {
            name: "weekly".into(),
            enabled: Some(true),
            model: None
        }]
    );
    assert!(key(&mut state, 'd').is_empty());
    assert_eq!(
        key(&mut state, 'y'),
        [Effect::RemoveStem {
            name: "weekly".into()
        }]
    );
    assert!(key(&mut state, 'd').is_empty());
    assert!(key(&mut state, 'x').is_empty(), "any other key keeps it");
    let fx = key(&mut state, 'n');
    assert!(germinates(&fx), "{fx:?}");
    Ok(())
}

#[test]
fn enter_opens_the_latest_run_and_says_so_when_there_is_none() -> Test {
    let mut state = ready();
    open(&mut state, list())?;
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.active_session.as_deref(), Some("s-1"));
    assert_ne!(state.overlays.top(), Some(Overlay::Stems));

    let mut state = ready();
    open(&mut state, list())?;
    let before = state.active_session.clone();
    update(&mut state, Msg::OverlayMove { delta: 1 });
    update(&mut state, Msg::OverlayAccept);
    assert_eq!(state.active_session, before);
    assert_eq!(state.overlays.top(), Some(Overlay::Stems));
    Ok(())
}

#[test]
fn slash_stem_opens_the_list_and_new_germinates() -> Test {
    let mut state = ready();
    let fx = common::submitted(&mut state, "/stem");
    assert_eq!(state.overlays.top(), Some(Overlay::Stems));
    assert!(fx.contains(&Effect::FetchStems), "{fx:?}");
    let mut state = ready();
    let fx = common::submitted(&mut state, "/stem new");
    assert!(germinates(&fx), "{fx:?}");
    let mut state = ready();
    assert!(common::submitted(&mut state, "/stem nope").is_empty());
    assert_ne!(state.overlays.top(), Some(Overlay::Stems));
    Ok(())
}

#[test]
fn a_change_rereads_the_list() -> Test {
    let mut state = ready();
    open(&mut state, list())?;
    assert_eq!(update(&mut state, Msg::StemsChanged), [Effect::FetchStems]);
    Ok(())
}

#[test]
fn the_list_is_reread_every_thirty_seconds_only_while_it_is_open() -> Test {
    let mut state = ready();
    assert!(update(&mut state, Msg::Tick { now: 100_000.0 }).is_empty());
    open(&mut state, list())?;
    assert_eq!(
        update(&mut state, Msg::Tick { now: 1_001_000.0 }),
        [Effect::FetchStems]
    );
    assert!(update(&mut state, Msg::Tick { now: 1_010_000.0 }).is_empty());
    assert_eq!(
        update(&mut state, Msg::Tick { now: 1_032_000.0 }),
        [Effect::FetchStems]
    );
    update(&mut state, Msg::PopOverlay);
    assert!(update(&mut state, Msg::Tick { now: 1_100_000.0 }).is_empty());
    Ok(())
}

#[test]
fn m_picks_the_stems_model_from_the_configured_models() -> Test {
    let mut state = ready();
    open(&mut state, list())?;
    update(
        &mut state,
        Msg::ModelsLoaded(vec![common::model("gpt-6.1", "chatgpt")?]),
    );
    key(&mut state, 'm');
    assert_eq!(state.overlays.top(), Some(Overlay::Models));
    assert_eq!(
        update(&mut state, Msg::OverlayAccept),
        [Effect::SetStem {
            name: "tidy".into(),
            enabled: None,
            model: Some("chatgpt/gpt-6.1".into())
        }]
    );
    assert_eq!(state.overlays.top(), Some(Overlay::Stems));
    assert!(state.stem_model.is_none());
    Ok(())
}

#[test]
fn a_stem_run_is_read_only() -> Test {
    let mut state = ready();
    open(&mut state, list())?;
    update(&mut state, Msg::OverlayAccept);
    let mut info = common::session_info("s-1", None, "stem:tidy", 1.0, 0.0)?;
    info.metadata = Some(json!({ "stem": "tidy", "trigger": "schedule" }));
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    assert!(state.stem_run());
    assert!(common::submitted(&mut state, "do something else").is_empty());
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|n| n.text.contains("read-only")),
        "{:?}",
        state.notice
    );
    Ok(())
}
