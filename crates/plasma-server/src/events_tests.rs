use super::Translator;
use plasma_kernel::kind;
use plasma_store::Event;
use serde_json::json;

#[test]
fn failed_step_and_execution_keep_sanitized_cause_and_retryability() {
    for (status, retryable) in [(400, false), (429, true)] {
        let cause = json!({"type":"provider","message":format!("provider returned HTTP {status}"),"retryable":retryable,"status":status});
        let mut translator = Translator::default();
        for (kind, expected) in [
            (kind::STEP_FAILED, "session.step.failed"),
            (kind::TURN_FINISHED, "session.execution.failed"),
        ] {
            let event = Event {
                stream_seq: 1,
                id: format!("event-{kind}"),
                aggregate_id: "session".into(),
                aggregate_seq: 1,
                kind: kind.into(),
                version: 1,
                created: 1,
                data: json!({"reason":"failed","error":format!("provider returned HTTP {status}"),"cause":cause,"message_id":"message"}),
            };
            let frames = translator.durable(&event);
            assert_eq!(
                frames
                    .iter()
                    .filter(|frame| frame.json["type"] == expected)
                    .count(),
                1
            );
            assert_eq!(frames[0].json["type"], expected);
            assert_eq!(frames[0].json["data"]["cause"], cause);
            if kind == kind::TURN_FINISHED {
                assert_eq!(frames[0].json["data"]["recoverable"], retryable);
            }
            let error = &frames[0].json["data"]["error"];
            let message = if kind == kind::STEP_FAILED {
                &error["message"]
            } else {
                error
            };
            assert_eq!(message, &json!(format!("provider returned HTTP {status}")));
        }
    }
}
