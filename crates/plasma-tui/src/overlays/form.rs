//! A pending form inside the request zone.
//!
//! Field editing is core state; this module renders the focused field, its
//! value, the options of a choice field, any validation error and structured
//! key hints.

use crate::layout::{clip_line, measure, wrap_spans};
use crate::sanitise::{one_line, sanitise};
use crate::theme::{TextRole, Theme};
use plasma_protocol::{FormField, FormInfo};
use plasma_tui_core::{
    FormInput, field_choices, field_label, field_options, typable, visible_fields,
};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

/// The rendered form and where its parts sit, so a short request zone can
/// keep the focused field and the key hints in view.
pub struct FormLines {
    pub lines: Vec<Line<'static>>,
    /// The rows that stay on top when the zone is short: the tabs and the
    /// question.
    pub head: usize,
    question: std::ops::Range<usize>,
    /// The rows of the highlighted choice, its description included.
    pub focus: std::ops::Range<usize>,
    /// The rows after the last field: any validation error and the hints.
    pub tail: usize,
}

/// The form inside the composer box, one question at a time: the questions
/// as tabs when there are several, the focused question, its choices with
/// their descriptions, any validation error and structured key hints.
///
/// In `room` rows every choice stays listed: when the descriptions do not fit,
/// only the highlighted choice keeps its own.
pub fn lines(
    form: &FormInfo,
    input: Option<&FormInput>,
    width: u16,
    room: usize,
    theme: Theme,
) -> FormLines {
    let full = render(form, input, width, false, theme);
    if full.lines.len() <= room {
        return full;
    }
    let mut compact = render(form, input, width, true, theme);
    if compact.head + compact.focus.len() + compact.tail <= room {
        return compact;
    }
    let mut tail = compact.lines.split_off(compact.lines.len() - compact.tail);
    tail.retain(|line| !line.spans.is_empty());
    let mut lines: Vec<_> = compact.lines[compact.question.clone()]
        .iter()
        .take(room.saturating_sub(2).max(1).min(room))
        .cloned()
        .collect();
    let head = lines.len();
    let tail_rows = tail.len().min(room.saturating_sub(head + 1));
    lines.extend(
        compact.lines[compact.focus]
            .iter()
            .take(room.saturating_sub(head + tail_rows))
            .cloned(),
    );
    let focus = head..lines.len();
    if tail_rows > 0 {
        lines.extend(tail.iter().take(tail_rows - 1).cloned());
        let last = input.map_or(0, FormInput::focus) + 1 >= visible_fields(form).len();
        let (esc_key, esc_verb) = esc_pair(form);
        lines.push(super::fit_key_hints(
            &[
                ("enter".to_string(), if last { "submit" } else { "next" }),
                (esc_key.to_string(), esc_verb),
            ],
            width,
            theme,
        ));
    }
    FormLines {
        lines,
        head,
        question: 0..head,
        focus,
        tail: tail_rows,
    }
}

fn render(
    form: &FormInfo,
    input: Option<&FormInput>,
    width: u16,
    compact: bool,
    theme: Theme,
) -> FormLines {
    let fields = visible_fields(form);
    let focus = input
        .map_or(0, FormInput::focus)
        .min(fields.len().saturating_sub(1));
    let mut lines: Vec<Line<'static>> = Vec::new();
    if fields.len() > 1 {
        lines.push(tabs(&fields, focus, input, width, theme));
        lines.push(Line::default());
    }
    let mut head = lines.len();
    let mut question_rows = head..head;
    let mut focus_rows = head..head;
    if let Some(field) = fields.get(focus) {
        let label = field_label(field);
        let question = match field_description(field) {
            Some(description) => description.to_string(),
            None if fields.len() == 1 && label == field.key() => form.title.clone(),
            None => label,
        };
        lines.extend(wrap_spans(
            &[
                Span::styled(
                    format!("{} ", theme.check()),
                    theme.style(TextRole::FormSelected),
                ),
                Span::styled(
                    one_line(&question).replace('\t', " "),
                    theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
                ),
            ],
            width,
        ));
        question_rows.end = lines.len();
        lines.push(Line::default());
        head = lines.len();
        let (rows, highlighted) = answer(field, input, width, compact, theme);
        focus_rows = head + highlighted.start..head + highlighted.end;
        lines.extend(rows);
    }
    let body = lines.len();
    if let Some(error) = input.and_then(FormInput::error) {
        lines.extend(wrap_spans(
            &[
                Span::styled(format!("{} ", theme.cross()), theme.style(TextRole::Failed)),
                Span::styled(
                    one_line(error).replace('\t', " "),
                    theme.style(TextRole::Failed),
                ),
            ],
            width,
        ));
    }
    lines.push(Line::default());
    let last = focus + 1 >= fields.len();
    lines.push(hint_line(
        fields.get(focus).copied(),
        fields.len(),
        last,
        form,
        width,
        theme,
    ));
    FormLines {
        tail: lines.len() - body,
        lines,
        head,
        question: question_rows,
        focus: focus_rows,
    }
}

/// One tab per question: the focused one highlighted, answered ones marked
/// with a green dot. Falls back to a compact `N/M` focused tab indicator when
/// all tabs do not fit `width`.
fn tabs(
    fields: &[&FormField],
    focus: usize,
    input: Option<&FormInput>,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let tab_label = |index: usize, field: &FormField| {
        if field_description(field).is_some() {
            one_line(&field_label(field)).replace('\t', " ")
        } else {
            (index + 1).to_string()
        }
    };
    let mut spans = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(
                format!("  {}  ", theme.separator()),
                theme.style(TextRole::Faint),
            ));
        }
        if answered(field, input) {
            spans.push(Span::styled(
                format!("{} ", theme.check()),
                theme.style(TextRole::Done),
            ));
        } else if index == focus {
            spans.push(Span::styled(
                format!("{} ", theme.arrow()),
                theme.style(TextRole::FormSelected),
            ));
        }
        let label = tab_label(index, field);
        spans.push(if index == focus {
            Span::styled(
                label,
                theme
                    .style(TextRole::FormSelected)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(label, theme.style(TextRole::Dim))
        });
    }
    let full = Line::from(spans);
    if crate::layout::measured(&full) <= usize::from(width) {
        return full;
    }
    let mut compact = vec![Span::styled(
        format!("{}/{} ", focus + 1, fields.len()),
        theme.style(TextRole::Faint),
    )];
    if let Some(field) = fields.get(focus) {
        if answered(field, input) {
            compact.push(Span::styled(
                format!("{} ", theme.check()),
                theme.style(TextRole::Done),
            ));
        } else {
            compact.push(Span::styled(
                format!("{} ", theme.arrow()),
                theme.style(TextRole::FormSelected),
            ));
        }
        compact.push(Span::styled(
            tab_label(focus, field),
            theme
                .style(TextRole::FormSelected)
                .add_modifier(Modifier::BOLD),
        ));
    }
    clip_line(Line::from(compact), width, theme)
}

fn answered(field: &FormField, input: Option<&FormInput>) -> bool {
    let Some(input) = input else {
        return false;
    };
    if matches!(field, FormField::Multiselect { .. }) {
        return !input.picks(field.key()).is_empty();
    }
    input
        .value(field.key())
        .is_some_and(|value| !value.is_empty())
}

/// The focused question's answer area: numbered choices with their
/// descriptions underneath, then a row for a typed answer where one is
/// allowed; or the typed value of a free-text field.
fn answer(
    field: &FormField,
    input: Option<&FormInput>,
    width: u16,
    compact: bool,
    theme: Theme,
) -> (Vec<Line<'static>>, std::ops::Range<usize>) {
    let value = input
        .and_then(|input| input.value(field.key()))
        .unwrap_or_default();
    let arrow = |current: bool| {
        Span::styled(
            if current {
                format!("{} ", theme.arrow())
            } else {
                "  ".to_string()
            },
            theme.style(TextRole::FormSelected),
        )
    };
    let typed = |value: &str| {
        let style = theme.style(TextRole::FormText).add_modifier(Modifier::BOLD);
        [
            Span::styled(sanitise(value).replace(['\n', '\t'], " "), style),
            Span::styled(theme.cursor().to_string(), style),
        ]
    };
    if let FormField::External { url, .. } = field {
        return (
            vec![clip_line(
                Line::from(vec![
                    Span::styled("open ", theme.style(TextRole::Faint)),
                    Span::styled(
                        one_line(url).replace('\t', " "),
                        theme.style(TextRole::Link),
                    ),
                ]),
                width,
                theme,
            )],
            0..1,
        );
    }
    let choices = field_choices(field);
    if choices.is_empty() {
        let mut row = vec![arrow(true)];
        row.extend(typed(value));
        return (vec![clip_line(Line::from(row), width, theme)], 0..1);
    }
    let multi = matches!(field, FormField::Multiselect { .. });
    let chosen = input.map_or(&[][..], |input| input.picks(field.key()));
    let highlighted = input.map_or(0, FormInput::option);
    let mut lines = Vec::new();
    let mut highlight = 0..0;
    for (position, (choice, label)) in choices.iter().enumerate() {
        let first = lines.len();
        let picked = if multi {
            chosen.contains(choice)
        } else {
            value == choice
        };
        let current = position == highlighted;
        let mut lead = vec![
            arrow(current),
            Span::styled(
                format!("{}. ", position + 1),
                theme.style(if current {
                    TextRole::FormSelected
                } else {
                    TextRole::FormOrdinal
                }),
            ),
        ];
        if multi {
            lead.push(Span::styled(
                format!("{} ", theme.checkbox(picked)),
                theme.style(if picked {
                    TextRole::FormSelected
                } else {
                    TextRole::Faint
                }),
            ));
        }
        let indent: usize = lead.iter().map(|span| measure(span.content.as_ref())).sum();
        let role = if current || picked {
            TextRole::FormSelected
        } else {
            TextRole::FormOption
        };
        let style = if current {
            theme.style(role).add_modifier(Modifier::BOLD)
        } else {
            theme.style(role)
        };
        lead.push(Span::styled(one_line(label).replace('\t', " "), style));
        lines.push(clip_line(Line::from(lead), width, theme));
        if let Some(description) = option_description(field, choice).filter(|_| current || !compact)
        {
            let room = u16::try_from(usize::from(width).saturating_sub(indent)).unwrap_or(width);
            for line in wrap_spans(
                &[Span::styled(
                    one_line(description).replace('\t', " "),
                    theme.style(TextRole::Faint),
                )],
                room,
            ) {
                let mut spans = vec![Span::raw(" ".repeat(indent))];
                spans.extend(line.spans);
                lines.push(clip_line(Line::from(spans), width, theme));
            }
        }
        if current {
            highlight = first..lines.len();
        }
    }
    if typable(field) {
        let current = highlighted >= choices.len();
        let mut row = vec![
            arrow(current),
            Span::styled(
                format!("{}. ", choices.len() + 1),
                theme.style(if current {
                    TextRole::FormSelected
                } else {
                    TextRole::FormOrdinal
                }),
            ),
        ];
        let custom = !value.is_empty() && !choices.iter().any(|(choice, _)| choice == value);
        if custom || current {
            row.extend(typed(if custom { value } else { "" }));
        }
        if !custom {
            row.push(Span::styled("other", theme.style(TextRole::Faint)));
        }
        if current {
            highlight = lines.len()..lines.len() + 1;
        }
        lines.push(clip_line(Line::from(row), width, theme));
    }
    (lines, highlight)
}

fn option_description<'a>(field: &'a FormField, value: &str) -> Option<&'a str> {
    field_options(field)
        .iter()
        .find(|option| option.value == value)
        .and_then(|option| option.description.as_deref())
        .filter(|description| !description.trim().is_empty())
}

fn hint_line(
    focused: Option<&FormField>,
    fields: usize,
    last: bool,
    form: &FormInfo,
    width: u16,
    theme: Theme,
) -> Line<'static> {
    let choices = focused.map(field_choices).unwrap_or_default();
    let multi = matches!(focused, Some(FormField::Multiselect { .. }));
    let mut pairs: Vec<(String, &str)> = Vec::new();
    if !choices.is_empty() {
        pairs.push((format!("{}{}", theme.up(), theme.down()), "select"));
    }
    if multi {
        pairs.push(("space".to_string(), "toggle"));
    }
    if fields > 1 {
        pairs.push((format!("{}{}", theme.left(), theme.right()), "tab"));
    }
    pairs.push(("enter".to_string(), if last { "submit" } else { "next" }));
    let (esc_key, esc_verb) = esc_pair(form);
    pairs.push((esc_key.to_string(), esc_verb));
    super::fit_key_hints(&pairs, width, theme)
}

fn esc_pair(form: &FormInfo) -> (&'static str, &'static str) {
    if plasma_tui_core::is_posted(form) {
        ("esc", "back")
    } else {
        ("esc", "dismiss")
    }
}

fn field_description(field: &FormField) -> Option<&str> {
    match field {
        FormField::String { description, .. }
        | FormField::Number { description, .. }
        | FormField::Integer { description, .. }
        | FormField::Boolean { description, .. }
        | FormField::Multiselect { description, .. }
        | FormField::External { description, .. } => description.as_deref(),
    }
}
