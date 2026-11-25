//! Launch arguments and location-scoped startup reads.

use plasma_protocol::LocationQuery;
use plasma_tui::wiring::{LaunchArgs, execute, initial_session};
use plasma_tui_core::{Effect, Msg};
use serde_json::json;

#[path = "support/local_backend.rs"]
mod local_backend;
use local_backend::RecordingBackend;

type Test = Result<(), String>;

#[tokio::test]
async fn the_first_location_read_asks_for_the_launch_directory() -> Test {
    let (client, recording) = RecordingBackend::new([Ok(json!({
        "directory": "/work/launch",
        "project": { "id": "prj_1", "directory": "/work/launch", "canonical": "/work/launch" }
    }))]);
    let location = LocationQuery::directory("/work/launch");
    let msg = execute(&client, Some(&location), Effect::FetchLocation).await;
    assert!(matches!(msg, Msg::LocationLoaded(_)), "{msg:?}");
    let calls = recording.finish();
    assert_eq!(calls[0].operation, "location.get");
    assert!(calls[0].params.is_empty() && calls[0].body.is_null());
    assert_eq!(
        calls[0].query,
        [("location[directory]".into(), "/work/launch".into())]
    );
    Ok(())
}

#[tokio::test]
async fn a_plain_launch_opens_a_fresh_prompt_and_an_explicit_session_wins() -> Test {
    let (client, recording) = RecordingBackend::new([]);
    let args = LaunchArgs::default();
    assert_eq!(initial_session(&client, &args).await?, None);
    let args = LaunchArgs {
        session_id: Some("ses_explicit".to_owned()),
        continue_session: true,
        ..args
    };
    assert_eq!(
        initial_session(&client, &args).await?.as_deref(),
        Some("ses_explicit")
    );
    assert!(recording.finish().is_empty());
    Ok(())
}
