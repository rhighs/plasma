//! SSE framing: multi-line data, comments, retry, split frames, EOF and the
//! per-frame cap.

use plasma_protocol::sse::{Frame, MAX_FRAME_BYTES, SseDecoder};
use std::error::Error;
use std::fs;
use std::path::PathBuf;

type Test = Result<(), Box<dyn Error>>;

fn fixture(name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("sse")
        .join(name);
    Ok(fs::read(path)?)
}

fn decode_all(chunks: impl IntoIterator<Item = Vec<u8>>) -> Vec<String> {
    let mut decoder = SseDecoder::new();
    chunks
        .into_iter()
        .flat_map(|chunk| decoder.push(&chunk))
        .filter_map(|frame| match frame {
            Frame::Data(data) => Some(data),
            Frame::Oversized => None,
        })
        .collect()
}

fn events(frames: &[String]) -> Result<Vec<String>, Box<dyn Error>> {
    frames
        .iter()
        .map(|frame| {
            let value: serde_json::Value = serde_json::from_str(frame)?;
            let event_type = value
                .get("type")
                .and_then(serde_json::Value::as_str)
                .ok_or("missing type")?;
            Ok(event_type.to_string())
        })
        .collect()
}

#[test]
fn frames_comments_heartbeats_and_retry_decode() -> Test {
    let bytes = fixture("frames.txt")?;
    let frames = decode_all([bytes]);
    let types = events(&frames)?;
    assert_eq!(
        types,
        ["server.connected", "session.text.delta", "task.updated"]
    );

    let multi_line: serde_json::Value = serde_json::from_str(&frames[1])?;
    assert_eq!(multi_line["data"]["text"], "hello");
    Ok(())
}

#[test]
fn split_frames_decode_identically_to_whole_frames() -> Test {
    let bytes = fixture("frames.txt")?;
    let whole = decode_all([bytes.clone()]);
    for size in [1, 2, 3, 7, 16] {
        let chunks: Vec<Vec<u8>> = bytes.chunks(size).map(<[u8]>::to_vec).collect();
        assert_eq!(decode_all(chunks), whole, "chunk size {size}");
    }
    Ok(())
}

#[test]
fn crlf_frames_decode_identically() -> Test {
    let lf = fixture("frames.txt")?;
    let text = String::from_utf8(lf)?;
    let crlf = text.replace('\n', "\r\n").into_bytes();
    assert_eq!(decode_all([crlf]), decode_all([text.into_bytes()]));
    Ok(())
}

#[test]
fn an_incomplete_final_frame_is_discarded() -> Test {
    let bytes = fixture("incomplete.txt")?;
    let mut decoder = SseDecoder::new();
    let frames: Vec<Frame> = bytes
        .chunks(5)
        .flat_map(|chunk| decoder.push(chunk))
        .collect();
    assert_eq!(frames.len(), 1);
    assert!(matches!(&frames[0], Frame::Data(data) if data.contains("server.connected")));
    assert_eq!(decoder.finish(), Vec::new());
    Ok(())
}

#[test]
fn a_frame_above_the_limit_is_dropped_and_the_stream_continues() -> Test {
    let bytes = fixture("oversized.txt")?;
    let mut decoder = SseDecoder::with_limit(128);
    let frames: Vec<Frame> = decoder.push(&bytes);
    assert_eq!(frames.len(), 2, "{frames:?}");
    assert_eq!(frames[0], Frame::Oversized);
    let Frame::Data(data) = &frames[1] else {
        return Err("expected the frame after the oversized one".into());
    };
    assert!(data.contains("evt_after"));
    Ok(())
}

#[test]
fn the_default_cap_is_sixteen_mebibytes() {
    assert_eq!(MAX_FRAME_BYTES, 16 * 1024 * 1024);
    assert_eq!(SseDecoder::new().limit(), MAX_FRAME_BYTES);
}

#[test]
fn a_frame_past_the_default_cap_is_rejected() -> Test {
    let mut decoder = SseDecoder::new();
    let mut oversized = b"data: ".to_vec();
    oversized.extend(std::iter::repeat_n(b'a', MAX_FRAME_BYTES + 1));
    oversized.extend_from_slice(b"\n\n");
    assert_eq!(decoder.push(&oversized), [Frame::Oversized]);
    assert_eq!(decoder.finish(), Vec::new());
    Ok(())
}

#[test]
fn an_empty_frame_yields_no_event() {
    let mut decoder = SseDecoder::new();
    assert_eq!(decoder.push(b"\n\n: heartbeat\n\n"), Vec::new());
}

#[test]
fn a_data_line_without_a_space_is_kept() {
    let mut decoder = SseDecoder::new();
    assert_eq!(
        decoder.push(b"data:{\"ok\":true}\n\n"),
        [Frame::Data("{\"ok\":true}".to_string())]
    );
}
