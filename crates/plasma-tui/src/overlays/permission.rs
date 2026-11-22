//! A pending permission inside the composer box.
//!
//! There is no auto-accept path: the only answers are the three numbered
//! choices (or their letter keys `a`, `s` and `d`), or escape, which rejects.

use crate::layout::{clip_line, wrap_spans};
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_protocol::PermissionRequest;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// The answers in key order.
const CHOICES: [&str; 3] = ["allow once", "allow always", "reject"];

/// A `workflow` ask's subject taken apart: `name: description (phases: ...)
/// path|inline|builtin sha256:hash`.
struct Facts {
    name: String,
    about: String,
    phases: Option<String>,
    from: String,
    hash: String,
}

fn workflow_facts(subject: &str) -> Option<Facts> {
    let (rest, hash) = subject.rsplit_once(' ')?;
    let hash = hash.strip_prefix("sha256:")?;
    let (head, from) = match rest.rfind(" (phases: ") {
        Some(i) => {
            let close = i + rest[i..].find(')')?;
            (&rest[..close + 1], rest[close + 1..].trim())
        }
        None => match rest.rsplit_once(' ') {
            Some((head, from)) if matches!(from, "inline" | "builtin") => (head, from),
            _ => match rest.rfind(" /") {
                Some(i) => (&rest[..i], rest[i + 1..].trim()),
                None => return None,
            },
        },
    };
    let (head, phases) = match head.rfind(" (phases: ") {
        Some(i) if head.ends_with(')') => {
            (&head[..i], Some(head[i + 10..head.len() - 1].to_string()))
        }
        _ => (head, None),
    };
    let (name, about) = head.split_once(": ")?;
    Some(Facts {
        name: name.to_string(),
        about: about.to_string(),
        phases,
        from: from.to_string(),
        hash: hash.to_string(),
    })
}

/// One labelled row per fact; a long value wraps under its own column.
fn fact_rows(facts: &Facts, width: u16, theme: Theme) -> Vec<Line<'static>> {
    const LABEL: usize = 9;
    let mut rows: Vec<(&str, &str, TextRole)> = vec![
        ("name", &facts.name, TextRole::Primary),
        ("about", &facts.about, TextRole::Dim),
    ];
    if let Some(phases) = &facts.phases {
        rows.push(("phases", phases, TextRole::Dim));
    }
    rows.push(("from", &facts.from, TextRole::Dim));
    rows.push(("sha256", &facts.hash, TextRole::Dim));
    let room = width.saturating_sub(u16::try_from(LABEL + 2).unwrap_or(11));
    let mut out = Vec::new();
    for (label, value, role) in rows {
        let body = crate::layout::wrap_text(&one_line(value), room, theme.style(role));
        for (i, mut line) in body.into_iter().enumerate() {
            let tag = if i == 0 {
                format!("  {label:<LABEL$}")
            } else {
                " ".repeat(LABEL + 2)
            };
            let mut spans = vec![Span::styled(tag, theme.style(TextRole::Faint))];
            spans.append(&mut line.spans);
            out.push(Line::from(spans));
        }
    }
    out
}

/// The permission header, its resources, the numbered answers and the hints.
pub fn lines(request: &PermissionRequest, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let mut header = vec![
        Span::styled(
            "! ".to_string(),
            theme.style(TextRole::Waiting).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            one_line(&request.action),
            theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(message) = &request.message {
        header.push(Span::styled(
            format!(" {} {}", theme.separator(), one_line(message)),
            theme.style(TextRole::Dim),
        ));
    }
    let mut lines = wrap_spans(&header, width);
    let facts = (request.action == "workflow")
        .then(|| request.resources.first().and_then(|r| workflow_facts(r)))
        .flatten();
    if let Some(facts) = &facts {
        lines.extend(fact_rows(facts, width, theme));
    }
    let resources = request
        .resources
        .iter()
        .map(|resource| one_line(resource))
        .collect::<Vec<_>>()
        .join(" ");
    if facts.is_none() && !resources.is_empty() {
        lines.extend(wrap_spans(
            &[Span::styled(
                format!("  {resources}"),
                theme.style(TextRole::Dim),
            )],
            width,
        ));
    }
    for (index, choice) in CHOICES.iter().enumerate() {
        lines.push(clip_line(
            Line::from(vec![
                Span::raw("    "),
                Span::styled(
                    format!("{}. ", index + 1),
                    theme.style(TextRole::FormOrdinal),
                ),
                Span::styled(*choice, theme.style(TextRole::FormOption)),
            ]),
            width,
            theme,
        ));
    }
    let hint = super::key_hints(
        &[
            "1/a allow".to_string(),
            "2/s always".to_string(),
            "3/d/esc reject".to_string(),
        ],
        theme,
    );
    lines.push(clip_line(
        Line::from(Span::styled(
            format!("  {hint}"),
            theme.style(TextRole::Faint),
        )),
        width,
        theme,
    ));
    lines
}
