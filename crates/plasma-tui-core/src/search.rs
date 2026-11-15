//! Literal search of retained transcript content, independent of display folding.

use crate::{BlockId, BlockKind, ToolInput, Transcript};
use std::ops::Range;

pub const BACK_LIMIT: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub id: BlockId,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub block: BlockId,
    pub bytes: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingPosition {
    pub anchor: Anchor,
    pub scroll: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    pub documents: Vec<Document>,
    pub matches: Vec<Anchor>,
    pub selected: usize,
    pub scroll: usize,
    back: Vec<ReadingPosition>,
}

impl Search {
    pub fn retained(transcript: &Transcript, session: &str) -> Self {
        let documents = transcript
            .blocks(session, true)
            .iter()
            .map(|block| {
                let (title, text) = match &block.kind {
                    BlockKind::User { text } => ("user", text.clone()),
                    BlockKind::Text { text, .. } => ("assistant", text.clone()),
                    BlockKind::Reasoning { text, .. } => ("reasoning", text.clone()),
                    BlockKind::ToolRun(run) => {
                        let mut text = String::new();
                        for call in &run.calls {
                            text.push_str(&call.name);
                            text.push('\n');
                            if let Some(tool) = transcript.messages(session).iter().find_map(|m| {
                                if m.id != block.id.message_id {
                                    return None;
                                }
                                match &m.kind {
                                    crate::MessageKind::Assistant(a) => {
                                        a.content.iter().find_map(|part| match part {
                                            crate::AssistantPart::Tool(tool)
                                                if tool.id == call.id =>
                                            {
                                                Some(tool)
                                            }
                                            _ => None,
                                        })
                                    }
                                    _ => None,
                                }
                            }) {
                                match &tool.input {
                                    ToolInput::Streaming(input) => text.push_str(input),
                                    ToolInput::Ready(input) => text.push_str(&input.to_string()),
                                }
                                text.push('\n');
                            }
                            if let Some(output) = &call.output {
                                text.push_str(output);
                                text.push('\n');
                            }
                            if let Some(error) = &call.error {
                                text.push_str(error);
                                text.push('\n');
                            }
                        }
                        ("tool input/output", text)
                    }
                    BlockKind::System { text } | BlockKind::Notice { text } => {
                        ("context", text.clone())
                    }
                    BlockKind::TaskNote { text, body, .. }
                    | BlockKind::Injection { text, body } => ("context", format!("{text}\n{body}")),
                    BlockKind::Skill { name, body } => ("skill", format!("{name}\n{body}")),
                    BlockKind::Compaction { summary, .. } => {
                        ("context", summary.clone().unwrap_or_default())
                    }
                    BlockKind::Rejected { text, reason, .. } => {
                        ("rejected", format!("{text}\n{reason}"))
                    }
                    BlockKind::Failed { text } => ("error", text.clone()),
                    BlockKind::McpFailed { server, reason } => {
                        ("mcp", format!("{server}\n{reason}"))
                    }
                    BlockKind::Hook(note) => ("hook", format!("{note:?}")),
                    BlockKind::Other { kind } => ("context", kind.clone()),
                };
                Document {
                    id: block.id.clone(),
                    title: title.to_string(),
                    text,
                }
            })
            .collect();
        Self {
            documents,
            ..Self::default()
        }
    }

    pub fn query(&mut self, query: &str) {
        self.matches.clear();
        self.selected = 0;
        self.scroll = 0;
        self.back.clear();
        if query.is_empty() {
            return;
        }
        let needle = fold(query).0;
        for doc in &self.documents {
            let (text, offsets) = fold(&doc.text);
            for (start, matched) in text.match_indices(&needle) {
                let Some(first) = offsets.get(start) else {
                    continue;
                };
                let Some(last) = offsets.get(start + matched.len() - 1) else {
                    continue;
                };
                let anchor = Anchor {
                    block: doc.id.clone(),
                    bytes: first.start..last.end,
                };
                if self.matches.last() != Some(&anchor) {
                    self.matches.push(anchor);
                }
            }
        }
    }

    pub fn current(&self) -> Option<&Anchor> {
        self.matches.get(self.selected)
    }

    pub fn document(&self) -> Option<&Document> {
        let anchor = self.current()?;
        self.documents.iter().find(|doc| doc.id == anchor.block)
    }

    pub fn navigate(&mut self, delta: isize) {
        if self.matches.is_empty() {
            return;
        }
        if let Some(anchor) = self.current().cloned() {
            if self.back.len() == BACK_LIMIT {
                self.back.remove(0);
            }
            self.back.push(ReadingPosition {
                anchor,
                scroll: self.scroll,
            });
        }
        self.selected = if delta < 0 {
            (self.selected + self.matches.len() - 1) % self.matches.len()
        } else {
            (self.selected + 1) % self.matches.len()
        };
        self.scroll = 0;
    }

    pub fn back(&mut self) {
        if let Some(position) = self.back.pop()
            && let Some(index) = self.matches.iter().position(|a| *a == position.anchor)
        {
            self.selected = index;
            self.scroll = position.scroll;
        }
    }

    pub fn scroll(&mut self, delta: isize) {
        self.scroll = self.scroll.saturating_add_signed(delta);
    }

    pub fn back_len(&self) -> usize {
        self.back.len()
    }
}

fn fold(text: &str) -> (String, Vec<Range<usize>>) {
    let mut folded = String::new();
    let mut offsets = Vec::new();
    for (start, ch) in text.char_indices() {
        let range = start..start + ch.len_utf8();
        // The round trip expands sharp s/ligatures and unifies sigma; dotless i
        // has no default Unicode caseless pair with ASCII i.
        let chars: String = if ch == '\u{131}' {
            ch.to_string()
        } else {
            ch.to_lowercase()
                .flat_map(char::to_uppercase)
                .flat_map(char::to_lowercase)
                .collect()
        };
        for _ in 0..chars.len() {
            offsets.push(range.clone());
        }
        folded.push_str(&chars);
    }
    (folded, offsets)
}
