use plasma_protocol::types::*;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn decode<T: serde::de::DeserializeOwned>(name: &str) -> Result<T, Box<dyn Error>> {
    let path = format!("{}/testdata/types/{name}", env!("CARGO_MANIFEST_DIR"));
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

#[test]
fn task_status_is_terminal_matches_finished_states() {
    for status in [
        TaskStatus::Pending,
        TaskStatus::Blocked,
        TaskStatus::Ready,
        TaskStatus::Running,
        TaskStatus::Waiting,
    ] {
        assert!(!status.is_terminal(), "{status:?}");
    }
    for status in [
        TaskStatus::Completed,
        TaskStatus::Failed,
        TaskStatus::Cancelled,
        TaskStatus::TimedOut,
    ] {
        assert!(status.is_terminal(), "{status:?}");
    }
}

#[test]
fn every_session_message_variant_decodes() -> Test {
    let page: MessagePage = decode("messages.json")?;
    assert_eq!(page.data.len(), 6);
    assert!(matches!(page.data[0], SessionMessage::User(_)));
    assert!(matches!(page.data[2], SessionMessage::Synthetic(_)));
    assert_eq!(page.cursor.next.as_deref(), Some("cursor_2"));
    let SessionMessage::Assistant(assistant) = &page.data[1] else {
        return Err("expected an assistant message".into());
    };
    assert_eq!(assistant.finish, Some(FinishReason::ToolCalls));
    assert!(matches!(
        &assistant.content[5],
        AssistantPart::Tool { state, .. } if matches!(state.as_ref(), ToolState::Error { .. })
    ));
    let SessionMessage::Compaction(compaction) = &page.data[5] else {
        return Err("expected a compaction".into());
    };
    assert_eq!(compaction.status, CompactionState::Failed);
    Ok(())
}

#[test]
fn event_envelope_decodes_and_dispatches_data() -> Test {
    let event: Event = serde_json::from_str(
        r#"{"id":"evt_1","type":"kernel.ready","created":1.0,"data":{},"durable":{"aggregateID":"ses_1","seq":2,"version":1}}"#,
    )?;
    assert_eq!(event.event_type, "kernel.ready");
    assert_eq!(event.durable.as_ref().map(|durable| durable.seq), Some(2));

    let payload: serde_json::Value = event.decode_data()?;
    assert_eq!(payload, serde_json::json!({}));
    let connected: Event =
        serde_json::from_str(r#"{"id":"evt_2","type":"kernel.ready","data":{}}"#)?;
    assert_eq!(connected.created, 0.0);
    Ok(())
}
