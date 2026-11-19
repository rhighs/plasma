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

#[test]
fn step_frames_carry_their_log_position_and_only_reported_usage() {
    let mut translator = Translator::default();
    for (seq, kind, usage, tokens) in [
        (6, kind::STEP_FINISHED, json!(null), json!(null)),
        (
            7,
            kind::STEP_FAILED,
            json!({"input":0,"output":0}),
            json!({"input":0.0,"output":0.0,"reasoning":0.0,"cache":{"read":0.0,"write":0.0}}),
        ),
    ] {
        let frames = translator.durable(&Event {
            stream_seq: seq,
            id: format!("event-{seq}"),
            aggregate_id: "child".into(),
            aggregate_seq: seq,
            kind: kind.into(),
            version: 1,
            created: 1,
            data: json!({"message_id":"message","aborted":true,"usage":usage}),
        });
        assert_eq!(frames[0].json["durable"]["aggregateID"], "child");
        assert_eq!(frames[0].json["durable"]["seq"], seq);
        assert_eq!(frames[0].json["data"]["tokens"], tokens);
    }
}
