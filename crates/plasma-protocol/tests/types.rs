//! Fixture decoding for the wire types with non-obvious shapes.

use plasma_protocol::types::*;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

#[test]
fn a_missing_list_or_flag_defaults() -> Test {
    let task: TaskInfo = serde_json::from_str(
        r#"{"id":"t","title":"x","parentID":"p","status":"running","time":{"created":1,"updated":1}}"#,
    )?;
    assert!(task.dependencies.is_empty());
    assert!(!task.background);
    Ok(())
}

fn decode<T: serde::de::DeserializeOwned>(name: &str) -> Result<T, Box<dyn Error>> {
    let path = format!("{}/testdata/types/{name}", env!("CARGO_MANIFEST_DIR"));
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

#[test]
fn every_session_message_variant_decodes() -> Test {
    let page: MessagePage = decode("messages.json")?;
    assert_eq!(page.data.len(), 12);
    assert!(matches!(page.data[11], SessionMessage::Idle(_)));
    assert_eq!(page.cursor.next.as_deref(), Some("cursor_2"));
    let SessionMessage::Assistant(assistant) = &page.data[1] else {
        return Err("expected an assistant message".into());
    };
    assert_eq!(assistant.finish, Some(FinishReason::ToolCalls));
    assert!(matches!(
        &assistant.content[5],
        AssistantPart::Tool {
            state: ToolState::Error { .. },
            ..
        }
    ));
    let SessionMessage::Compaction(compaction) = &page.data[10] else {
        return Err("expected a compaction".into());
    };
    assert_eq!(compaction.status, CompactionState::Failed);
    Ok(())
}

#[test]
fn event_envelope_decodes_and_dispatches_data() -> Test {
    let event: Event = serde_json::from_str(
        r#"{"id":"evt_1","type":"server.connected","created":1.0,"data":{},"durable":{"aggregateID":"ses_1","seq":2,"version":1}}"#,
    )?;
    assert_eq!(event.event_type, "server.connected");
    assert_eq!(event.durable.as_ref().map(|durable| durable.seq), Some(2));

    let payload: serde_json::Value = event.decode_data()?;
    assert_eq!(payload, serde_json::json!({}));
    // The server's live `server.connected` frame has no `created` field; the
    // stream must not treat that as a malformed event.
    let connected: Event =
        serde_json::from_str(r#"{"id":"evt_2","type":"server.connected","data":{}}"#)?;
    assert_eq!(connected.created, 0.0);
    Ok(())
}
