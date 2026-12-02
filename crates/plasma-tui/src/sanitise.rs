use plasma_tui_core::composer::{is_control, skip_escape};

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

pub fn is_clean(input: &str) -> bool {
    !input.chars().any(|ch| ch == '\u{1b}' || is_control(ch))
}

pub fn one_line(input: &str) -> String {
    sanitise(input)
        .replace('\t', " ")
        .split('\n')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
