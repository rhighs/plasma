//! Mermaid fences drawn as the diagrams the server lays out.
//!
//! A closed fence asks the server once per source and width. Until the answer
//! arrives the fence draws as code; a fence the server cannot lay out stays
//! code.

use crate::layout::clip_line;
use crate::theme::{TextRole, Theme};
use plasma_protocol::{MermaidDiagram, MermaidRun};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::{HashMap, HashSet};

/// The widest layout the server makes.
pub const MAX_WIDTH: u16 = 120;
/// How many layouts can be retained or in flight at once.
const LIMIT: usize = 64;

type Key = (String, u16);

#[derive(Debug, Default)]
pub struct Diagrams {
    known: HashMap<Key, Option<MermaidDiagram>>,
    asked: HashSet<Key>,
    wanted: Vec<Key>,
}

impl Diagrams {
    /// The diagram for `source` at `width`: `None` while it is being laid
    /// out, which asks for it on first sight, and `Some(None)` when the
    /// server cannot lay it out.
    pub fn get(&mut self, source: &str, width: u16) -> Option<Option<&MermaidDiagram>> {
        let key = (source.to_string(), width);
        if !self.known.contains_key(&key) {
            if !self.asked.contains(&key) && self.known.len() + self.asked.len() >= LIMIT {
                return Some(None);
            }
            if self.asked.insert(key.clone()) {
                self.wanted.push(key);
            }
            return None;
        }
        self.known.get(&key).map(Option::as_ref)
    }

    /// The layouts to ask the server for, each once.
    pub fn take_wanted(&mut self) -> Vec<(String, u16)> {
        std::mem::take(&mut self.wanted)
    }

    pub fn insert(&mut self, source: String, width: u16, diagram: Option<MermaidDiagram>) {
        let key = (source, width);
        self.asked.remove(&key);
        if self.known.len() < LIMIT || self.known.contains_key(&key) {
            self.known.insert(key, diagram);
        }
    }

    /// Whether a layout was asked for and has not arrived.
    pub fn waiting(&self) -> bool {
        !self.asked.is_empty()
    }
}

/// The rows of a laid-out diagram, clipped to `width`.
pub fn lines(diagram: &MermaidDiagram, width: u16, theme: Theme) -> Vec<Line<'static>> {
    diagram
        .lines
        .iter()
        .map(|runs| {
            let spans: Vec<Span<'static>> = runs.iter().map(|run| span(run, theme)).collect();
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}

fn span(run: &MermaidRun, theme: Theme) -> Span<'static> {
    let style = theme.style(run.style.as_deref().map_or(TextRole::DiagramText, role));
    let style = if run.bold {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    };
    let style = if run.italic {
        style.add_modifier(Modifier::ITALIC)
    } else {
        style
    };
    Span::styled(run.text.clone(), style)
}

/// The role of a diagram style. Fades and ramps, such as `nodeEdgeFade3`,
/// take the role of the line they fade.
fn role(style: &str) -> TextRole {
    let base = style.trim_end_matches(|ch: char| ch.is_ascii_digit());
    let base = base
        .strip_suffix("Fade")
        .or_else(|| base.strip_suffix("Ramp"))
        .unwrap_or(base);
    match base {
        "edge" | "nodeEdge" | "databaseEdge" | "request" | "response" | "transition"
        | "stateDeparture" | "branch" | "period" | "active" | "critical" | "highlight" => {
            TextRole::DiagramEdge
        }
        "node" | "database" | "label" | "participant" | "note" | "noteBadge" | "state"
        | "noteText" | "title" | "event" | "task" | "milestone" | "commit" | "merge"
        | "reverse" => TextRole::DiagramText,
        _ => TextRole::DiagramLine,
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagrams, LIMIT};

    #[test]
    fn excess_diagrams_fall_back_without_restarting_pending_layouts() {
        let mut diagrams = Diagrams::default();
        for i in 0..LIMIT {
            assert!(diagrams.get(&i.to_string(), 80).is_none());
        }
        assert!(matches!(diagrams.get("extra", 80), Some(None)));
        for (source, width) in diagrams.take_wanted() {
            diagrams.insert(source, width, None);
        }
        assert!(!diagrams.waiting());
        for i in 0..LIMIT {
            assert!(matches!(diagrams.get(&i.to_string(), 80), Some(None)));
        }
        assert!(matches!(diagrams.get("extra", 80), Some(None)));
        assert!(!diagrams.waiting());
    }
}
