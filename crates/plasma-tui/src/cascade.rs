//! The `cascade` keyword: the whole word, in any case, that opts a turn in to
//! model-written workflows. The rule mirrors the kernel's `opts_in`.

use crate::theme::Theme;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

const WORD: &str = "cascade";

/// The char ranges of every whole-word `cascade` in `text`.
pub fn ranges(text: &str) -> Vec<(usize, usize)> {
    let lower = text.to_ascii_lowercase();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    for (i, _) in lower.match_indices(WORD) {
        let before = lower[..i].chars().next_back();
        let after = lower[i + WORD.len()..].chars().next();
        if before.is_some_and(word) || after.is_some_and(word) {
            continue;
        }
        let start = lower[..i].chars().count();
        out.push((start, start + WORD.len()));
    }
    out
}

/// `text` as spans in `base`, each letter of a keyword in its rainbow hue.
pub fn spans(text: &str, base: Style, theme: Theme) -> Vec<Span<'static>> {
    let marks = ranges(text);
    if marks.is_empty() {
        return vec![Span::styled(text.to_string(), base)];
    }
    let mut out = Vec::new();
    let mut plain = String::new();
    for (n, c) in text.chars().enumerate() {
        match marks.iter().find(|&&(a, b)| n >= a && n < b) {
            Some(&(a, _)) => {
                if !plain.is_empty() {
                    out.push(Span::styled(std::mem::take(&mut plain), base));
                }
                let style = base
                    .patch(theme.rainbow(n - a))
                    .add_modifier(Modifier::BOLD);
                out.push(Span::styled(c.to_string(), style));
            }
            None => plain.push(c),
        }
    }
    if !plain.is_empty() {
        out.push(Span::styled(plain, base));
    }
    out
}
