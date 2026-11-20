//! SSE framing: multi-line data, comments, retry, split frames, EOF and the
//! per-frame cap.

use plasma_protocol::sse::{Frame, SseDecoder};
use std::error::Error;
use std::path::PathBuf;

type Test = Result<(), Box<dyn Error>>;

fn fixture(name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/sse")
        .join(name);
    Ok(std::fs::read(path)?)
}

fn decode_all(chunks: impl IntoIterator<Item = Vec<u8>>) -> Vec<Frame> {
    let mut decoder = SseDecoder::new();
    let mut frames: Vec<Frame> = chunks
        .into_iter()
        .flat_map(|chunk| decoder.push(&chunk))
        .collect();
    frames.extend(decoder.finish());
    frames
}

#[test]
fn frames_decode_the_same_whole_split_or_crlf() -> Test {
    let bytes = fixture("frames.txt")?;
    let whole = decode_all([bytes.clone()]);
    let types: Vec<String> = whole
        .iter()
        .map(|frame| match frame {
            Frame::Data(data) => serde_json::from_str::<serde_json::Value>(data)
                .map(|v| v["type"].as_str().unwrap_or_default().to_string()),
            Frame::Oversized => Ok("oversized".into()),
        })
        .collect::<Result<_, _>>()?;
    assert_eq!(
        types,
        ["server.connected", "session.text.delta", "task.updated"]
    );
    for size in [1, 3, 7] {
        let chunks = bytes.chunks(size).map(<[u8]>::to_vec);
        assert_eq!(decode_all(chunks), whole, "chunk size {size}");
    }
    let crlf = String::from_utf8(bytes)?.replace('\n', "\r\n").into_bytes();
    assert_eq!(decode_all([crlf]), whole);
    Ok(())
}

#[test]
fn an_incomplete_final_frame_is_discarded() -> Test {
    let frames = decode_all(fixture("incomplete.txt")?.chunks(5).map(<[u8]>::to_vec));
    assert!(matches!(&frames[..], [Frame::Data(data)] if data.contains("server.connected")));
    Ok(())
}

#[test]
fn oversized_multiline_frames_are_discarded_through_the_blank_line() {
    let wire = b"data: 123456\r\ndata: no\r\n\r\ndata: yes\r\n\r\n";
    let mut decoder = SseDecoder::with_limit(11);
    let frames: Vec<_> = wire.chunks(1).flat_map(|byte| decoder.push(byte)).collect();
    assert_eq!(frames, [Frame::Oversized, Frame::Data("yes".into())]);
}

#[test]
fn normalized_newline_counts_toward_frame_cap() {
    for eol in ["\n", "\r\n"] {
        let mut decoder = SseDecoder::with_limit(10);

        // The completed comment and data lines retain 2 and 8 bytes.
        let exact = format!(":{eol}data: x{eol}");
        assert!(decoder.push(exact.as_bytes()).is_empty());
        assert_eq!(decoder.push(eol.as_bytes()), [Frame::Data("x".into())]);

        // One extra comment byte reaches the cap before the final line ends.
        let over = format!("::{eol}data: x");
        assert!(decoder.push(over.as_bytes()).is_empty());
        assert_eq!(decoder.push(eol.as_bytes()), [Frame::Oversized]);

        let next = format!("{eol}data: y{eol}{eol}");
        assert_eq!(decoder.push(next.as_bytes()), [Frame::Data("y".into())]);
    }
}

#[test]
fn a_frame_above_the_limit_is_dropped_and_the_stream_continues() -> Test {
    let frames = SseDecoder::with_limit(128).push(&fixture("oversized.txt")?);
    assert!(
        matches!(&frames[..], [Frame::Oversized, Frame::Data(data)] if data.contains("evt_after")),
        "{frames:?}"
    );
    Ok(())
}
