//! Literal search of retained transcript content, independent of display folding.

use crate::{Block, BlockId, BlockKind, ToolInput, Transcript};
use std::ops::Range;
use std::sync::Arc;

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

/// A place in the fullscreen transcript: a block and the row inside it, so a
/// width change or a fold moves the rows but not the place. A view that
/// followed the newest output returns to following it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub block: BlockId,
    pub row: usize,
    pub follow: bool,
}

/// A scroll the fullscreen view applies on its next draw, once it can measure
/// the rows of a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Jump {
    /// Reveal a search hit and remember where the jump started.
    Hit(BlockId),
    Return(Reading),
}

/// The bounded stack of places a search jump left, newest last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Back(Vec<Reading>);

impl Back {
    pub fn push(&mut self, reading: Reading) {
        if self.0.len() == BACK_LIMIT {
            self.0.remove(0);
        }
        self.0.push(reading);
    }

    pub fn pop(&mut self) -> Option<Reading> {
        self.0.pop()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    pub documents: Vec<Document>,
    pub matches: Vec<Anchor>,
    pub selected: usize,
    /// Rows the view is moved from the one that shows the selected match.
    pub scroll: isize,
    /// The last move went past the first or last match.
    pub wrapped: bool,
}

impl Search {
    pub fn retained(transcript: &Transcript, session: &str, blocks: &[Arc<Block>]) -> Self {
        let documents = blocks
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
                            if let Some(tool) =
                                transcript
                                    .messages(session)
                                    .iter()
                                    .find_map(|m| match &m.kind {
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
                                    })
                            {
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
        self.wrapped = false;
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
        let len = self.matches.len();
        if len == 0 {
            return;
        }
        let (next, wrapped) = if delta < 0 {
            match self.selected.checked_sub(1) {
                Some(prev) => (prev, false),
                None => (len - 1, len > 1),
            }
        } else if self.selected + 1 < len {
            (self.selected + 1, false)
        } else {
            (0, len > 1)
        };
        self.selected = next;
        self.wrapped = wrapped;
        self.scroll = 0;
    }

    pub fn scroll(&mut self, delta: isize) {
        self.scroll = self.scroll.saturating_add(delta);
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
