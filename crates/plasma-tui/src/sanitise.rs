//! Strip terminal control from every untrusted string before it reaches a cell.
//!
//! Assistant text, reasoning, tool output, form content and script previews all
//! arrive from the server or another process. A byte the renderer did not emit
//! must never reach the terminal: OSC 52 can write the clipboard, OSC 8 can hide
//! a link, a pasted paste terminator can end bracketed paste early, and stray
//! C0/C1 bytes move the cursor. Everything here is stripped, never escaped.

/// Sanitise one untrusted string.
///
/// Keeps `\n` and `\t`; strips every other C0 control, DEL and C1 control,
/// the Unicode bidi marks, embeddings, overrides and isolates, Unicode tag
/// characters (invisible text, and the renderer's own link carrier), complete
/// OSC/DCS/APC/PM/SOS sequences, CSI sequences including SGR, and any
/// remaining escape byte. A bare `\r` disappears, so CRLF becomes LF.
///
/// Bidi controls are format characters, not controls, so the terminal backstop
/// keeps them; on a terminal that reorders text they can make an approved
/// command read differently from the one that runs.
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

fn is_control(ch: char) -> bool {
    let code = u32::from(ch);
    (code < 0x20 && ch != '\n' && ch != '\t')
        || code == 0x7f
        || (0x80..=0x9f).contains(&code)
        || is_bidi_control(ch)
        || ('\u{e0000}'..='\u{e007f}').contains(&ch)
}

/// U+061C, U+200E, U+200F, U+202A–U+202E and U+2066–U+2069.
fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

/// Consume the body of an escape sequence, leaving `chars` after it.
///
/// OSC, DCS, SOS, PM and APC end at BEL or ST; CSI ends at its final byte in
/// `0x40..=0x7e`; an unknown escape consumes only the escape byte.
fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    let Some(kind) = chars.peek().copied() else {
        return;
    };
    if kind == '[' {
        chars.next();
        for next in chars.by_ref() {
            let code = u32::from(next);
            if (0x40..=0x7e).contains(&code) {
                break;
            }
        }
        return;
    }
    if matches!(kind, ']' | 'P' | 'X' | '^' | '_') {
        chars.next();
        while let Some(next) = chars.next() {
            if next == '\u{07}' {
                break;
            }
            if next == '\u{1b}' {
                if chars.peek() == Some(&'\\') {
                    chars.next();
                }
                break;
            }
        }
    }
}
