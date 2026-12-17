use crate::layout::clip_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{AppState, Mode, ModeState, commands, fuzzy};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;

pub const POPUP_ROWS: usize = 6;

pub const ARG_CAP: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupKind {
    Slash,
    Mention,
    Arg,
}

impl PopupKind {
    pub fn trigger(self) -> char {
        match self {
            Self::Slash => '/',
            Self::Mention => '@',
            Self::Arg => ' ',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupItem {
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
    pub mode: Option<ModeState>,
    pub file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Popup {
    pub kind: PopupKind,
    pub start: usize,
    pub end: usize,
    pub query: String,
    pub items: Vec<PopupItem>,
    pub selected: usize,
}

impl Popup {
    pub fn selected_item(&self) -> Option<&PopupItem> {
        self.items.get(self.selected)
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let count = self.items.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(count) as usize;
    }
}

pub fn popup(state: &AppState, selected: usize) -> Option<Popup> {
    let (kind, start, cursor, query) = trigger(state)?;
    let items = match kind {
        PopupKind::Slash => slash_items(state, &query),
        PopupKind::Mention => mention_items(state, &query),
        PopupKind::Arg => arg_items(state, &query),
    };
    if items.is_empty() {
        return None;
    }
    Some(Popup {
        kind,
        start,
        end: cursor,
        query,
        selected: selected.min(items.len().saturating_sub(1)),
        items,
    })
}

pub fn mention_query(state: &AppState) -> Option<String> {
    let (kind, _, _, query) = trigger(state)?;
    (kind == PopupKind::Mention && !query.is_empty()).then_some(query)
}

fn trigger(state: &AppState) -> Option<(PopupKind, usize, usize, String)> {
    let editor = state.composer.editor();
    if editor.mode() == Mode::Shell {
        return None;
    }
    let text = editor.text();
    if text.is_empty() {
        return None;
    }
    if text.is_ascii() {
        let bytes = text.as_bytes();
        let cursor = editor.cursor().min(bytes.len());
        let token_start = bytes[..cursor]
            .iter()
            .rposition(u8::is_ascii_whitespace)
            .map_or(0, |index| index + 1);
        let in_mention = token_start < cursor && bytes.get(token_start) == Some(&b'@');
        if !in_mention
            && bytes[0] == b'/'
            && let Some(gap) = bytes.iter().position(u8::is_ascii_whitespace)
            && gap < cursor
            && bytes[gap] == b' '
            && commands::find(&text[1..gap]).is_some()
        {
            let start = gap + 1;
            let query = &text[start..cursor];
            if !query.contains('\n') && !query.starts_with(['/', '@']) {
                return Some((PopupKind::Arg, start, cursor, query.to_owned()));
            }
        }
        let kind = match bytes.get(token_start).filter(|_| token_start < cursor)? {
            b'/' => PopupKind::Slash,
            b'@' => PopupKind::Mention,
            _ => return None,
        };
        if kind == PopupKind::Slash && bytes.get(token_start + 1) == Some(&b'/') {
            return None;
        }
        return Some((
            kind,
            token_start,
            cursor,
            text[token_start + 1..cursor].to_owned(),
        ));
    }
    let chars: Vec<char> = text.chars().collect();
    let cursor = editor.cursor().min(chars.len());
    let start = chars[..cursor]
        .iter()
        .rposition(|value| value.is_whitespace())
        .map_or(0, |index| index + 1);
    let in_mention = start < cursor && chars.get(start) == Some(&'@');
    if !in_mention && let Some((arg_start, query)) = arg_trigger(&chars, cursor) {
        return Some((PopupKind::Arg, arg_start, cursor, query));
    }
    let kind = match chars.get(start).filter(|_| start < cursor)? {
        '/' => PopupKind::Slash,
        '@' => PopupKind::Mention,
        _ => return None,
    };
    if kind == PopupKind::Slash && chars.get(start + 1) == Some(&'/') {
        return None;
    }
    Some((
        kind,
        start,
        cursor,
        chars[start + 1..cursor].iter().collect(),
    ))
}

fn arg_trigger(chars: &[char], cursor: usize) -> Option<(usize, String)> {
    if chars.first() != Some(&'/') {
        return None;
    }
    let gap = chars.iter().position(|value| value.is_whitespace())?;
    if gap >= cursor || chars[gap] != ' ' {
        return None;
    }
    let name: String = chars[1..gap].iter().collect();
    commands::find(&name)?;
    let start = gap + 1;
    let query: String = chars[start..cursor].iter().collect();
    (!query.contains('\n') && !query.starts_with(['/', '@'])).then_some((start, query))
}

enum Slash<'a> {
    Server(&'a plasma_protocol::CommandInfo),
    Builtin(&'static plasma_tui_core::CommandSpec),
}

impl Slash<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Server(command) => &command.name,
            Self::Builtin(spec) => spec.name,
        }
    }
}

fn slash_items(state: &AppState, query: &str) -> Vec<PopupItem> {
    let server = state
        .catalog
        .commands
        .items
        .iter()
        .filter(|command| commands::find(&command.name).is_none())
        .map(Slash::Server);
    let builtin = commands::discoverable().map(Slash::Builtin);
    let matched = fuzzy::filter(server.chain(builtin).collect(), query, Slash::name);
    let modes = if matched.iter().any(|c| matches!(c, Slash::Builtin(..))) {
        state.modes()
    } else {
        Vec::new()
    };
    let mode_of = |name: &str| {
        modes
            .iter()
            .find(|(command, _)| *command == name)
            .map(|(_, mode)| mode.clone())
    };
    let items: Vec<PopupItem> = matched
        .into_iter()
        .map(|candidate| match candidate {
            Slash::Server(command) => PopupItem {
                value: command.name.clone(),
                label: format!("/{}", command.name),
                detail: match (&command.args, &command.description) {
                    (Some(args), Some(d)) => Some(format!("{args} · {d}")),
                    (Some(args), None) => Some(args.clone()),
                    (None, d) => d.clone(),
                },
                file: None,
                mode: None,
            },
            Slash::Builtin(spec) => PopupItem {
                value: spec.name.to_string(),
                label: format!("/{}", spec.name),
                detail: Some(if spec.args.is_empty() {
                    spec.description.to_string()
                } else {
                    format!("{} · {}", spec.args, spec.description)
                }),
                file: None,
                mode: mode_of(spec.name),
            },
        })
        .collect();
    items
}

fn arg_items(state: &AppState, query: &str) -> Vec<PopupItem> {
    let name: String = state
        .composer
        .editor()
        .text()
        .chars()
        .skip(1)
        .take_while(|value| !value.is_whitespace())
        .collect();
    let cands = plasma_tui_core::slash::arg_candidates(state, &name);
    let mut items: Vec<PopupItem> = fuzzy::filter(cands, query.trim_start(), |c| c.0.as_str())
        .into_iter()
        .map(|(value, detail)| PopupItem {
            label: value.clone(),
            value,
            detail,
            file: None,
            mode: None,
        })
        .collect();
    items.truncate(ARG_CAP);
    items
}

fn mention_items(state: &AppState, query: &str) -> Vec<PopupItem> {
    let mut seen = BTreeSet::new();
    let mut named: Vec<PopupItem> = Vec::new();
    for agent in &state.catalog.agents.items {
        if !seen.insert(agent.id.clone()) {
            continue;
        }
        named.push(PopupItem {
            value: agent.id.clone(),
            label: format!("@{}", agent.id),
            detail: Some(agent.name.clone()),
            file: None,
            mode: None,
        });
    }
    let mut items = fuzzy::filter(named, query, |item| item.value.as_str());
    let files = &state.catalog.files;
    if files.query == query
        && let Some(directory) = &files.directory
    {
        let entries = files
            .entries
            .iter()
            .filter(|entry| seen.insert(entry.path.clone()))
            .map(|entry| {
                let directory_entry = entry.kind == plasma_protocol::FileEntryKind::Directory;
                PopupItem {
                    value: entry.path.clone(),
                    label: format!("@{}", entry.path),
                    detail: Some(if directory_entry { "directory" } else { "file" }.to_string()),
                    file: Some(
                        std::path::Path::new(directory)
                            .join(&entry.path)
                            .to_string_lossy()
                            .into_owned(),
                    ),
                    mode: None,
                }
            })
            .collect();
        items.extend(fuzzy::filter(entries, query, |item| item.value.as_str()));
    }
    items
}

pub fn accept(state: &mut AppState, popup: &Popup) -> bool {
    let Some(item) = popup.selected_item() else {
        return false;
    };
    let editor = state.composer.editor_mut();
    let chars: Vec<char> = editor.text().chars().collect();
    let start = popup.start.min(chars.len());
    let end = popup.end.min(chars.len()).max(start);
    let end = end
        + chars[end..]
            .iter()
            .take_while(|ch| !ch.is_whitespace())
            .count();
    let clean = crate::sanitise::sanitise(&item.value).replace(['\n', '\t'], " ");
    let insertion = match popup.kind {
        PopupKind::Slash => format!("/{clean}"),
        PopupKind::Mention if chars.get(end).is_some_and(|ch| ch.is_whitespace()) => {
            format!("@{clean}")
        }
        PopupKind::Mention => format!("@{clean} "),
        PopupKind::Arg => clean.clone(),
    };
    editor.replace_range(start, end, &insertion);
    if let Some(absolute) = &item.file {
        state.composer.attach_file(clean, absolute.clone());
    }
    true
}

pub(crate) fn complete_for_submit(state: &mut AppState, popup: &Popup) {
    if state.composer.mode() != Mode::Prompt {
        return;
    }
    if popup.kind == PopupKind::Arg {
        if !popup.query.trim().is_empty() {
            accept(state, popup);
        }
        return;
    }
    if popup.kind != PopupKind::Slash {
        return;
    }
    let draft = state.composer.draft();
    if draft.chars().take(popup.start).all(char::is_whitespace)
        && draft.chars().nth(popup.end).is_none_or(char::is_whitespace)
    {
        accept(state, popup);
    }
}

fn wrapped_rows(
    state: &AppState,
    available: u16,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> (Vec<Line<'static>>, Option<usize>) {
    let editor = state.composer.editor();
    let chars: Vec<char> = editor.text().chars().collect();
    let cursor = if focused {
        editor.cursor().min(chars.len())
    } else {
        usize::MAX
    };
    let selection = editor.selection().filter(|_| focused);
    let cmds = command_ranges(state, &chars);
    let pastes: Vec<_> = editor.paste_spans().collect();
    let mut rows = Vec::new();
    let mut line_start = 0usize;
    let mut cursor_row = None;
    while line_start <= chars.len() {
        let line_end = chars[line_start..]
            .iter()
            .position(|value| *value == '\n')
            .map_or(chars.len(), |index| line_start + index);
        let (spans, cursor_span) = line_spans(
            &chars[line_start..line_end],
            line_start,
            (cursor, caret),
            selection,
            (&cmds, &pastes),
            theme,
        );
        let (mut wrapped, row_in_line) =
            crate::layout::wrap_spans_cursor(&spans, available, cursor_span);
        if wrapped.is_empty() {
            wrapped.push(Line::default());
        }
        if let Some(local) = row_in_line {
            cursor_row = Some(rows.len() + local);
        }
        rows.extend(wrapped);
        if line_end >= chars.len() {
            break;
        }
        line_start = line_end + 1;
    }
    (rows, cursor_row)
}

fn known_command(state: &AppState, name: &str) -> bool {
    plasma_tui_core::composer::is_known_command(&state.catalog.commands.items, name)
        || plasma_tui_core::composer::is_known_skill(&state.catalog.skills.items, name)
        || commands::find(name).is_some()
}

fn command_ranges(state: &AppState, chars: &[char]) -> Vec<(usize, usize)> {
    if state.composer.editor().mode() == Mode::Shell {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let boundary = i == 0 || chars[i - 1].is_whitespace();
        if boundary && chars[i] == '/' {
            let end = chars[i..]
                .iter()
                .position(|value| value.is_whitespace())
                .map_or(chars.len(), |n| i + n);
            let name: String = chars[i + 1..end].iter().collect();
            if !name.starts_with('/') && known_command(state, &name) {
                out.push((i, end));
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

fn marker_of(state: &AppState, theme: Theme) -> String {
    match state.composer.editor().mode() {
        Mode::Prompt => format!("{} ", theme.arrow()),
        Mode::Shell => "! ".to_string(),
    }
}

fn delivery_label(state: &AppState, width: u16) -> Option<String> {
    let label = if state.composer.mode() == Mode::Shell {
        state.active_session()?;
        "shell"
    } else if plasma_tui_core::slash::draft_is_command(state) {
        return None;
    } else if state.composer.delivery() == plasma_protocol::InputIntent::Queue {
        "queue"
    } else {
        return None;
    };
    let room = usize::from(width.saturating_sub(5));
    (crate::layout::measure(label) <= room).then(|| label.to_owned())
}

pub(crate) fn delivery_rule(
    state: &AppState,
    width: u16,
    theme: Theme,
    show_intent: bool,
) -> Line<'static> {
    use crate::layout::{rule_line, titled_rule};

    if width == 0 {
        return Line::default();
    }
    if show_intent && let Some(label) = delivery_label(state, width) {
        return titled_rule(&label, width, theme);
    }
    clip_line(rule_line(width, theme), width, theme)
}

pub fn pending_lines(
    pending: &[plasma_tui_core::prompt::PendingPrompt],
    width: u16,
    rows: u16,
    now: f64,
    theme: Theme,
) -> Vec<Line<'static>> {
    use plasma_tui_core::prompt::PendingPhase;
    if rows == 0 || width == 0 || pending.is_empty() {
        return Vec::new();
    }
    let visible = if pending.len() <= usize::from(rows) {
        pending.len().min(2)
    } else {
        usize::from(rows).saturating_sub(1).clamp(1, 2)
    };
    let mut ordered: Vec<_> = pending.iter().collect();
    ordered.sort_by_key(|item| item.intent == plasma_protocol::InputIntent::Queue);
    let mut queued = 0;
    let mut lines = Vec::new();
    for item in ordered.into_iter().take(visible) {
        let (mark, role) = match item.phase {
            PendingPhase::Submitting | PendingPhase::Preparing => (
                if theme.color_tier() == crate::theme::ColorTier::Mono {
                    theme.bullet().to_string()
                } else {
                    theme.spinner(now).to_string()
                },
                TextRole::Running,
            ),
            PendingPhase::Checking => (theme.bullet().to_string(), TextRole::Waiting),
            PendingPhase::Steer => (theme.user_mark().to_string(), TextRole::Faint),
            PendingPhase::Queued => {
                queued += 1;
                (queued.to_string(), TextRole::Queued)
            }
        };
        let mut details = Vec::new();
        if rows == 1 && pending.len() > visible {
            details.push(format!("{} pending", pending.len()));
        }
        if item.phase != PendingPhase::Steer {
            details.push(item.label.clone());
        }
        if item.attachments > 0 {
            details.push(format!("{} attached", item.attachments));
        }
        let mut head = format!("{mark} ");
        if !details.is_empty() {
            head.push_str(&details.join("  "));
            head.push_str(": ");
        }
        let text = crate::sanitise::sanitise(&item.text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let text = crate::layout::fit_end(
            &text,
            usize::from(width).saturating_sub(crate::layout::measure(&head)),
            theme.overflow(),
        );
        lines.push(clip_line(
            Line::from(vec![
                Span::styled(head, theme.style(role)),
                Span::styled(text, theme.user_style()),
            ]),
            width,
            theme,
        ));
    }
    let hidden = pending.len().saturating_sub(visible);
    if hidden > 0 && usize::from(rows) > visible {
        lines.push(clip_line(
            Line::from(Span::styled(
                format!("  +{hidden} pending"),
                theme.style(TextRole::Dim),
            )),
            width,
            theme,
        ));
    }
    lines
}

pub fn prompt_lines(state: &AppState, width: u16, theme: Theme) -> Vec<Line<'static>> {
    prompt_lines_focused(state, width, theme, true, true)
}

pub fn prompt_lines_focused(
    state: &AppState,
    width: u16,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> Vec<Line<'static>> {
    prompt_lines_with_cursor(state, width, theme, focused, caret).0
}

pub(crate) fn prompt_lines_with_cursor(
    state: &AppState,
    width: u16,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> (Vec<Line<'static>>, Option<usize>) {
    let marker = marker_of(state, theme);
    let marker_width = u16::try_from(crate::layout::measure(&marker)).unwrap_or(2);
    let available = width.saturating_sub(marker_width).max(1);

    if state.composer.editor().text().is_empty() {
        let mut spans = vec![
            Span::styled(
                marker,
                theme
                    .style(TextRole::ComposerMarker)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                match (focused, caret) {
                    (true, true) => theme.cursor().to_string(),
                    (true, false) => " ".to_string(),
                    (false, _) => String::new(),
                },
                theme
                    .style(TextRole::ComposerText)
                    .add_modifier(Modifier::BOLD),
            ),
        ];
        if let Some(text) = placeholder(state, available.saturating_sub(1), theme) {
            spans.push(Span::styled(text, theme.style(TextRole::Faint)));
        }
        return (
            vec![clip_line(Line::from(spans), width, theme)],
            focused.then_some(0),
        );
    }

    let (mut rows, cursor_row) = wrapped_rows(state, available, theme, focused, caret);
    for (index, row) in rows.iter_mut().enumerate() {
        let prefix = if index == 0 {
            marker.clone()
        } else {
            "  ".to_string()
        };
        let mut spans = vec![Span::styled(
            prefix,
            theme
                .style(TextRole::ComposerMarker)
                .add_modifier(Modifier::BOLD),
        )];
        spans.append(&mut row.spans);
        *row = Line::from(spans);
    }
    (rows, cursor_row)
}

fn placeholder(state: &AppState, room: u16, theme: Theme) -> Option<String> {
    if !state.home_visible() {
        return None;
    }
    let head = "start a new session";
    let dir = state.location.directory()?;
    let dir = crate::sanitise::one_line(dir);
    if dir.trim().is_empty() {
        return Some(head.to_string());
    }
    let room = usize::from(room).saturating_sub(head.len() + 4);
    if room < 4 {
        return Some(head.to_string());
    }
    let dir = crate::overlays::sessions::short_dir(&dir, room, theme.overflow());
    Some(format!("{head} in {dir}"))
}

type Marks<'a> = (&'a [(usize, usize)], &'a [(usize, usize)]);

fn line_spans(
    line: &[char],
    offset: usize,
    (cursor, caret): (usize, bool),
    selection: Option<(usize, usize)>,
    (cmds, pastes): Marks<'_>,
    theme: Theme,
) -> (Vec<Span<'static>>, Option<usize>) {
    let text: String = line.iter().collect();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut cursor_span: Option<usize> = None;
    let push_span = |spans: &mut Vec<Span<'static>>,
                     cursor_span: &mut Option<usize>,
                     chunk: String,
                     style: Style,
                     is_cursor: bool| {
        if is_cursor {
            *cursor_span = Some(spans.len());
            spans.push(Span::styled(chunk, style));
            return;
        }
        let last_idx = spans.len().checked_sub(1);
        if last_idx.is_some()
            && *cursor_span != last_idx
            && let Some(last) = spans.last_mut()
            && last.style == style
        {
            last.content.to_mut().push_str(&chunk);
            return;
        }
        spans.push(Span::styled(chunk, style));
    };
    let mut index = 0usize;
    let mut column = 0usize;
    for grapheme in text.graphemes(true) {
        let start = offset + index;
        let end = start + grapheme.chars().count();
        let under_cursor = cursor >= start && cursor < end;
        let selected = selection.is_some_and(|(from, to)| start < to && end > from);
        let inside = |ranges: &[(usize, usize)]| {
            ranges.iter().any(|&(from, to)| start >= from && start < to)
        };
        let role = if inside(pastes) {
            TextRole::ComposerPaste
        } else if inside(cmds) {
            TextRole::ComposerCommand
        } else {
            TextRole::ComposerText
        };
        let mut style = theme.style(role);
        if selected {
            style = style.add_modifier(Modifier::REVERSED);
        }
        if grapheme == "\t" {
            let stop = 4 - column % 4;
            column += stop;
            if under_cursor && caret {
                push_span(
                    &mut spans,
                    &mut cursor_span,
                    " ".to_string(),
                    style
                        .add_modifier(Modifier::REVERSED)
                        .add_modifier(Modifier::BOLD),
                    true,
                );
                if stop > 1 {
                    push_span(
                        &mut spans,
                        &mut cursor_span,
                        " ".repeat(stop - 1),
                        style,
                        false,
                    );
                }
            } else {
                push_span(
                    &mut spans,
                    &mut cursor_span,
                    " ".repeat(stop),
                    style,
                    under_cursor,
                );
            }
        } else {
            let clean = crate::sanitise::sanitise(grapheme);
            if !clean.is_empty() {
                column += crate::layout::measure(&clean);
                if under_cursor && caret {
                    style = style
                        .add_modifier(Modifier::REVERSED)
                        .add_modifier(Modifier::BOLD);
                }
                push_span(&mut spans, &mut cursor_span, clean, style, under_cursor);
            }
        }
        index = end - offset;
    }
    let line_end = offset + line.len();
    if cursor == line_end {
        cursor_span = Some(spans.len());
        spans.push(Span::styled(
            if caret { theme.cursor() } else { " " }.to_string(),
            theme
                .style(TextRole::ComposerText)
                .add_modifier(Modifier::BOLD),
        ));
    }
    (spans, cursor_span)
}

pub fn popup_lines(popup: &Popup, width: u16, theme: Theme) -> Vec<Line<'static>> {
    popup_lines_in(popup, width, POPUP_ROWS, theme)
}

pub fn popup_lines_in(
    popup: &Popup,
    width: u16,
    max_rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let limit = max_rows.min(POPUP_ROWS);
    if limit == 0 || width == 0 {
        return Vec::new();
    }
    if popup.items.is_empty() {
        return vec![clip_line(
            Line::from(Span::styled("no matches", theme.style(TextRole::Faint))),
            width,
            theme,
        )];
    }
    let window = popup_window(popup.items.len(), popup.selected, limit);
    popup.items[window.clone()]
        .iter()
        .enumerate()
        .map(|(offset, item)| {
            let index = window.start + offset;
            let selected = index == popup.selected;
            let mark = if selected {
                format!("{} ", theme.arrow())
            } else {
                "  ".to_string()
            };
            let mut spans = vec![Span::styled(
                mark,
                theme.style(if selected {
                    TextRole::FormSelected
                } else {
                    TextRole::Faint
                }),
            )];
            spans.push(Span::styled(
                crate::sanitise::one_line(&item.label),
                theme
                    .style(if selected {
                        TextRole::FormSelected
                    } else {
                        TextRole::Primary
                    })
                    .add_modifier(if selected {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ));
            if let Some(mode) = &item.mode {
                spans.push(Span::styled(
                    format!(" {}", crate::sanitise::one_line(&mode.text)),
                    theme
                        .style(match mode.on {
                            Some(true) => TextRole::ModeOn,
                            Some(false) => TextRole::Faint,
                            None => TextRole::ModeValue,
                        })
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ));
            }
            if let Some(detail) = &item.detail {
                spans.push(Span::styled(
                    format!(
                        "  {}",
                        theme.chrome_text(&crate::sanitise::one_line(detail))
                    ),
                    theme.style(TextRole::Faint),
                ));
            }
            clip_line(Line::from(spans), width, theme)
        })
        .collect()
}

fn popup_window(total: usize, selected: usize, height: usize) -> std::ops::Range<usize> {
    let height = height.max(1).min(total);
    let end = (selected + 1).max(height).min(total);
    let start = end.saturating_sub(height);
    start..end
}

#[cfg(test)]
mod completion_tests {
    use super::{AppState, complete_for_submit, popup};
    use plasma_tui_core::{Msg, Overlay, update};

    #[test]
    fn delivery_stays_visible_as_the_border_widens() {
        use super::delivery_rule;
        use crate::layout::measured;
        use crate::theme::{ColorTier, GlyphTier, Theme};
        use plasma_protocol::InputIntent;

        let mut state = AppState::default();
        let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
        state.composer.set_delivery(InputIntent::Steer);
        for width in [0, 10, 20, 63, 80] {
            let line = delivery_rule(&state, width, theme, true);
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(!text.contains("steer"), "{width}: {text}");
            assert!(!text.contains("Delivery"), "{width}: {text}");
        }
        state.composer.set_delivery(InputIntent::Queue);
        for width in [0, 9, 10, 19, 20, 34, 35, 44, 45, 62, 63, 80] {
            let line = delivery_rule(&state, width, theme, true);
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(measured(&line) <= usize::from(width), "{width}: {text}");
            assert_eq!(text.contains("queue"), width >= 10, "{width}: {text}");
        }

        let line = delivery_rule(&state, 40, theme, false);
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(!text.contains("queue"));

        for draft in ["/", "//path", "/unregistered example"] {
            state.composer.set_draft(draft);
            assert_eq!(super::delivery_label(&state, 24).as_deref(), Some("queue"));
        }
        state.composer.set_draft("/help");
        assert_eq!(super::delivery_label(&state, 80), None);
    }

    #[test]
    fn submit_runs_the_highlighted_command_without_rewriting_prose() {
        let mut state = AppState::default();
        state.composer.set_draft("/");
        let Some(mut menu) = popup(&state, 0) else {
            unreachable!("slash menu");
        };
        let Some(help) = menu.items.iter().position(|item| item.value == "help") else {
            unreachable!("help command");
        };
        menu.selected = help;
        complete_for_submit(&mut state, &menu);
        assert_eq!(state.composer.draft(), "/help");
        update(&mut state, Msg::SubmitPrompt);
        assert_eq!(state.overlays.top(), Some(Overlay::Help));
        assert!(state.composer.draft().is_empty());

        state.composer.set_draft("text /hel");
        let Some(menu) = popup(&state, 0) else {
            unreachable!("slash menu in prose");
        };
        complete_for_submit(&mut state, &menu);
        assert_eq!(state.composer.draft(), "text /hel");
    }

    #[test]
    fn accepting_a_slash_command_mid_word_replaces_the_whole_token() {
        for (draft, cursor, expected) in [
            ("/help", 4, "/help"),
            ("/help", 2, "/help"),
            ("/help later", 4, "/help later"),
        ] {
            let mut state = AppState::default();
            state.composer.set_draft(draft);
            state.composer.editor_mut().set_cursor(cursor);
            let Some(mut menu) = popup(&state, 0) else {
                unreachable!("slash menu for {draft}");
            };
            let Some(help) = menu.items.iter().position(|item| item.value == "help") else {
                unreachable!("help command");
            };
            menu.selected = help;
            assert!(super::accept(&mut state, &menu));
            assert_eq!(state.composer.draft(), expected, "{draft} at {cursor}");
        }
    }

    #[test]
    fn accepting_a_mention_mid_word_replaces_the_whole_token() {
        for (draft, cursor, expected) in [
            ("@buil", 5, "@build "),
            ("@build", 3, "@build "),
            ("@bu rest", 3, "@build rest"),
            ("@bu rest", 2, "@build rest"),
        ] {
            let mut state = AppState::default();
            state.catalog.agents.items = vec![plasma_protocol::AgentInfo {
                id: "build".into(),
                name: "Build".into(),
                description: None,
                model: None,
            }];
            state.composer.set_draft(draft);
            state.composer.editor_mut().set_cursor(cursor);
            let Some(menu) = popup(&state, 0) else {
                unreachable!("mention menu for {draft}");
            };
            assert_eq!(menu.kind, super::PopupKind::Mention);
            assert!(super::accept(&mut state, &menu));
            assert_eq!(state.composer.draft(), expected, "{draft} at {cursor}");
        }
    }

    #[test]
    fn accepting_a_command_argument_mid_word_replaces_the_whole_token() {
        for (draft, cursor, expected) in [
            ("/review br", 10, "/review branch"),
            ("/review branch", 10, "/review branch"),
            ("/review brxyz", 10, "/review branch"),
        ] {
            let mut state = AppState::default();
            state.composer.set_draft(draft);
            state.composer.editor_mut().set_cursor(cursor);
            let Some(menu) = popup(&state, 0) else {
                unreachable!("arg menu for {draft}");
            };
            assert_eq!(menu.kind, super::PopupKind::Arg);
            assert_eq!(
                menu.selected_item().map(|i| i.value.as_str()),
                Some("branch")
            );
            assert!(super::accept(&mut state, &menu));
            assert_eq!(state.composer.draft(), expected, "{draft} at {cursor}");
        }
    }

    #[test]
    fn shell_mode_suppresses_completion_popup_and_multiline_tracks_cursor_row() {
        use super::prompt_lines_with_cursor;
        use crate::theme::{ColorTier, GlyphTier, Theme};
        use plasma_tui_core::Mode;

        let mut state = AppState::default();
        state.composer.editor_mut().set_mode(Mode::Shell);
        state.composer.set_draft("/help");
        assert!(popup(&state, 0).is_none());
        state.composer.set_draft("cat @src");
        assert!(popup(&state, 0).is_none());

        state.composer.editor_mut().set_mode(Mode::Prompt);
        state
            .composer
            .set_draft("line0\nline1\nline2\nline3\nline4\nline5");
        let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
        let (rows, cursor) = prompt_lines_with_cursor(&state, 40, theme, true, true);
        assert_eq!(rows.len(), 6);
        assert_eq!(cursor, Some(5));
        state.composer.editor_mut().set_cursor(0);
        let (_, cursor) = prompt_lines_with_cursor(&state, 40, theme, true, true);
        assert_eq!(cursor, Some(0));
    }
}
