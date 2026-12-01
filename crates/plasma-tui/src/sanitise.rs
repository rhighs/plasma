//! Strip terminal control sequences from untrusted text before it reaches a cell.
//!
//! Assistant text, reasoning, tool output, and form content arrive from external
//! sources. Bytes the renderer did not emit must never reach the terminal (OSC 52
//! clipboard writes, OSC 8 hidden links, stray C0/C1 bytes, or bidi reordering).

use plasma_tui_core::composer::{is_control, skip_escape};

/// Strip C0/C1 controls (keeping `\n` and `\t`), DEL, bidi controls, Unicode tag
/// characters, CSI/OSC/DCS/APC/PM/SOS escape sequences, and stray ESC bytes.
pub fn sanitise(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\n' | '\t' => out.push(ch),
            '\u{1b}' => skip_escape(&mut chars),
            c if is_control(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// Whether [`sanitise`] would return `input` unchanged.
pub fn is_clean(input: &str) -> bool {
    !input.chars().any(|ch| ch == '\u{1b}' || is_control(ch))
}

/// Sanitise one untrusted string and collapse it onto one line. Used for list
/// details, where a wrapped server description would otherwise break a row.
pub fn one_line(input: &str) -> String {
    sanitise(input)
        .replace('\t', " ")
        .split('\n')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
