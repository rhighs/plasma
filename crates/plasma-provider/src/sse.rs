use crate::error::Error;

const MAX_FRAME: usize = 16 << 20;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    pub event: Option<String>,
    pub data: String,
}

/// Normalizes `\r\n` and standalone `\r` to `\n`, strips a leading UTF-8 BOM
/// once at stream start, and splits SSE frames on blank lines.
#[derive(Debug, Default)]
pub(crate) struct Decoder {
    buf: Vec<u8>,
    last_cr: bool,
    bom_checked: bool,
}

const UTF8_BOM: &[u8; 3] = b"\xEF\xBB\xBF";

impl Decoder {
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Frame>, Error> {
        for &b in chunk {
            if b == b'\n' {
                if self.last_cr {
                    self.last_cr = false;
                    continue;
                }
                self.buf.push(b'\n');
            } else if b == b'\r' {
                self.buf.push(b'\n');
                self.last_cr = true;
            } else {
                self.last_cr = false;
                self.buf.push(b);
            }
        }
        if !self.bom_checked {
            if self.buf.len() >= UTF8_BOM.len() {
                if self.buf.starts_with(UTF8_BOM) {
                    self.buf.drain(..UTF8_BOM.len());
                }
                self.bom_checked = true;
            } else if !self.buf.is_empty() && !UTF8_BOM.starts_with(&self.buf) {
                self.bom_checked = true;
            }
        }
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
        let mut raw = std::mem::take(&mut self.buf);
        if !self.bom_checked && raw.starts_with(UTF8_BOM) {
            raw.drain(..UTF8_BOM.len());
        }
        self.bom_checked = true;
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
        let frames = d.push(b":1}\r\n\r\n: comment\n\ndata: a\ndata: b\n\n")?;
        assert_eq!(
            frames,
            vec![
                Frame {
                    event: Some("a".into()),
                    data: "{\"x\":1}".into()
                },
                Frame {
                    event: None,
                    data: "a\nb".into()
                },
            ]
        );
        assert_eq!(d.finish(), None);
        Ok(())
    }

    #[test]
    fn strips_leading_utf8_bom_and_normalizes_standalone_cr() -> Result<(), Error> {
        // Whole BOM + standalone CR line endings.
        let mut d = Decoder::default();
        let frames = d.push(b"\xEF\xBB\xBFevent: msg\rdata: one\rdata: two\r\rdata: three\r\r")?;
        assert_eq!(
            frames,
            vec![
                Frame {
                    event: Some("msg".into()),
                    data: "one\ntwo".into(),
                },
                Frame {
                    event: None,
                    data: "three".into(),
                },
            ]
        );
        assert_eq!(d.finish(), None);

        // BOM split across chunks + CRLF split across chunks (must not split frame).
        let mut d = Decoder::default();
        assert!(d.push(b"\xEF")?.is_empty());
        assert!(d.push(b"\xBB\xBFdata: part1\r")?.is_empty());
        let frames = d.push(b"\ndata: part2\r\n\r\n")?;
        assert_eq!(
            frames,
            vec![Frame {
                event: None,
                data: "part1\npart2".into(),
            }]
        );
        assert_eq!(d.finish(), None);
        Ok(())
    }
}
