use crate::error::Error;

const MAX_FRAME: usize = 16 << 20;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    pub event: Option<String>,
    pub data: String,
}

/// Provider JSON never carries a raw CR, so CRs are dropped and frames split
/// on a blank line.
#[derive(Debug, Default)]
pub(crate) struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Frame>, Error> {
        self.buf.extend(chunk.iter().filter(|b| **b != b'\r'));
        let mut frames = Vec::new();
        while let Some(end) = self.buf.windows(2).position(|w| w == b"\n\n") {
            let raw: Vec<u8> = self.buf.drain(..end + 2).collect();
            frames.extend(parse(&raw[..end]));
        }
        if self.buf.len() > MAX_FRAME {
            return Err(Error::Decode("frame exceeds 16 MiB".into()));
        }
        Ok(frames)
    }

    pub fn finish(&mut self) -> Option<Frame> {
        let raw = std::mem::take(&mut self.buf);
        parse(&raw)
    }
}

fn parse(raw: &[u8]) -> Option<Frame> {
    let text = String::from_utf8_lossy(raw);
    let mut frame = Frame::default();
    let mut data = Vec::new();
    for line in text.lines() {
        let (k, v) = line.split_once(':').unwrap_or((line, ""));
        let v = v.strip_prefix(' ').unwrap_or(v);
        match k {
            "event" => frame.event = Some(v.to_owned()),
            "data" => data.push(v),
            _ => {}
        }
    }
    if data.is_empty() {
        return None;
    }
    frame.data = data.join("\n");
    Some(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_frames_across_chunks() -> Result<(), Error> {
        let mut d = Decoder::default();
        assert!(d.push(b"event: a\r\ndata: {\"x\"")?.is_empty());
        let frames = d.push(b":1}\r\n\r\n: comment\n\ndata: [DONE]\n\n")?;
        assert_eq!(
            frames,
            vec![
                Frame {
                    event: Some("a".into()),
                    data: "{\"x\":1}".into()
                },
                Frame {
                    event: None,
                    data: "[DONE]".into()
                },
            ]
        );
        assert_eq!(d.finish(), None);
        Ok(())
    }

    #[test]
    fn joins_multiline_data() -> Result<(), Error> {
        let mut d = Decoder::default();
        let frames = d.push(b"data: a\ndata: b\n\n")?;
        assert_eq!(
            frames,
            vec![Frame {
                event: None,
                data: "a\nb".into()
            }]
        );
        Ok(())
    }
}
