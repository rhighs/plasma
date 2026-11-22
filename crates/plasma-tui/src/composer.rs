//! The prompt editor's rendering, cursor and slash/`@` completion popups.
//!
//! Editing lives in the core; this module only turns the editor state into
//! cells and derives the completion list from the catalogues the server sent.
//! A popup never submits: accepting it inserts text and leaves the cursor after
//! the inserted token.

use crate::layout::{clip_line, wrap_spans};
use crate::select::CopyRow;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::{AppState, Mode, ModeState, commands, fuzzy};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::collections::BTreeSet;
use unicode_segmentation::UnicodeSegmentation;

/// The most rows a completion popup occupies.
pub const POPUP_ROWS: usize = 6;

/// The most argument candidates a popup lists.
pub const ARG_CAP: usize = 50;

/// Which trigger opened the popup.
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

/// One completable item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupItem {
    /// Text inserted after the trigger.
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
    /// False for a slash command the server did not advertise.
    pub known: bool,
    /// The state of the mode this command switches, as the footer shows it.
    pub mode: Option<ModeState>,
    /// The absolute path of a file match; accepting it attaches the file.
    pub file: Option<String>,
}

/// An open completion popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Popup {
    pub kind: PopupKind,
    /// Char index of the trigger.
    pub start: usize,
    /// Char index of the cursor when the popup was derived.
    pub end: usize,
    pub query: String,
    pub items: Vec<PopupItem>,
    pub selected: usize,
}

impl Popup {
    /// The item accept would insert.
    pub fn selected_item(&self) -> Option<&PopupItem> {
        self.items.get(self.selected)
    }

    /// Move the selection, wrapping at both ends.
    pub fn move_selection(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let count = self.items.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(count) as usize;
    }
}

/// Derive the popup for the current editor position.
///
/// A slash or `@` trigger opens at a token boundary and closes once whitespace
/// separates it from the cursor. Only matching commands are listed, so an
/// unmatched slash token stays text.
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

/// The `@` query being typed, which the file lookup answers. `None` outside
/// a mention or before its first character.
pub fn mention_query(state: &AppState) -> Option<String> {
    let (kind, _, _, query) = trigger(state)?;
    (kind == PopupKind::Mention && !query.is_empty()).then_some(query)
}

/// The trigger the cursor is in: its kind, char index, the cursor and the
/// text typed after it.
fn trigger(state: &AppState) -> Option<(PopupKind, usize, usize, String)> {
    let editor = state.composer.editor();
    let chars: Vec<char> = editor.text().chars().collect();
    let cursor = editor.cursor().min(chars.len());
    if let Some((start, query)) = arg_trigger(state, &chars, cursor) {
        return Some((PopupKind::Arg, start, cursor, query));
    }
    // The trigger is the first character of the token under the cursor, so a
    // `/` inside an `@src/main.rs` path stays part of the mention.
    let start = chars[..cursor]
        .iter()
        .rposition(|value| value.is_whitespace())
        .map_or(0, |index| index + 1);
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

/// The argument being typed after a leading `/<command> `: where it starts and
/// its text. `None` unless the command has candidates.
fn arg_trigger(state: &AppState, chars: &[char], cursor: usize) -> Option<(usize, String)> {
    if chars.first() != Some(&'/') {
        return None;
    }
    let gap = chars.iter().position(|value| value.is_whitespace())?;
    if gap >= cursor || chars[gap] != ' ' {
        return None;
    }
    let name: String = chars[1..gap].iter().collect();
    let spec = commands::find(&name)?;
    if !commands::available(state.unsupported, spec.name) {
        return None;
    }
    let start = gap + 1;
    let query: String = chars[start..cursor].iter().collect();
    (!query.contains('\n') && !query.starts_with(['/', '@'])).then_some((start, query))
}

/// A slash candidate before it becomes a popup row: names are scored first,
/// so labels, usage and mode strings are built only for the matches.
enum Slash<'a> {
    Server(&'a plasma_protocol::CommandInfo),
    Workflow(&'a plasma_protocol::WorkflowDefinition),
    Builtin(&'static plasma_tui_core::CommandSpec),
}

impl Slash<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Server(command) => &command.name,
            Self::Workflow(definition) => &definition.name,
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
        .filter(|command| command.name != "login" && commands::find(&command.name).is_none())
        .map(Slash::Server);
    let builtin = commands::completed(query)
        .filter(|spec| commands::available(state.unsupported, spec.name))
        .map(Slash::Builtin);
    let workflows = state
        .active_session()
        .into_iter()
        .flat_map(|sid| state.workflow.definitions(sid))
        .filter(|d| {
            d.name != "login"
                && !d.name.chars().any(char::is_whitespace)
                && commands::find(&d.name).is_none()
                && !plasma_tui_core::is_known_command(&state.catalog.commands.items, &d.name)
                && !plasma_tui_core::is_known_skill(&state.catalog.skills.items, &d.name)
        })
        .map(Slash::Workflow);
    let matched = fuzzy::filter(
        server.chain(builtin).chain(workflows).collect(),
        query,
        Slash::name,
    );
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
                known: true,
                file: None,
                mode: None,
            },
            Slash::Workflow(definition) => PopupItem {
                value: definition.name.clone(),
                label: format!("/{}", definition.name),
                detail: Some(
                    definition
                        .description
                        .clone()
                        .unwrap_or_else(|| "workflow".into()),
                ),
                known: true,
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
                known: true,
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
            known: true,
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
            known: true,
            file: None,
            mode: None,
        });
    }
    for reference in &state.catalog.references.items {
        if reference.hidden.unwrap_or(false) || !seen.insert(reference.name.clone()) {
            continue;
        }
        named.push(PopupItem {
            value: reference.name.clone(),
            label: format!("@{}", reference.name),
            detail: Some(reference.path.clone()),
            known: true,
            file: None,
            mode: None,
        });
    }
    let mut items = fuzzy::filter(named, query, |item| item.value.as_str());
    // Files answer the exact query typed; an older answer waits for the next.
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
                    known: true,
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

/// Insert the selected item. Returns false when the popup has no usable item.
pub fn accept(state: &mut AppState, popup: &Popup) -> bool {
    let Some(item) = popup.selected_item() else {
        return false;
    };
    if !item.known {
        return false;
    }
    let editor = state.composer.editor_mut();
    let chars: Vec<char> = editor.text().chars().collect();
    let start = popup.start.min(chars.len());
    let end = popup.end.min(chars.len()).max(start);
    let before: String = chars[..start].iter().collect();
    let after: String = chars[end..].iter().collect();
    let insertion = match popup.kind {
        PopupKind::Slash => format!("/{}", item.value),
        PopupKind::Mention => format!("@{} ", item.value),
        PopupKind::Arg => item.value.clone(),
    };
    let next = format!("{before}{insertion}{after}");
    editor.set_text(next);
    editor.set_cursor(start + insertion.chars().count());
    if let Some(absolute) = &item.file {
        state
            .composer
            .attach_file(item.value.clone(), absolute.clone());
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

/// The wrapped rows of every logical line of the draft, with the cursor and
/// any selection drawn in place and the marker not yet added.
fn groups(
    state: &AppState,
    available: u16,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> (Vec<char>, Vec<(usize, Vec<Line<'static>>)>) {
    let editor = state.composer.editor();
    let chars: Vec<char> = editor.text().chars().collect();
    let cursor = if focused {
        editor.cursor().min(chars.len())
    } else {
        usize::MAX
    };
    let selection = editor.selection().filter(|_| focused);
    let cmds = command_ranges(state, &chars);
    let pastes: Vec<(usize, usize)> = plasma_tui_core::placeholders(editor.text())
        .into_iter()
        .map(|(start, end, _)| (start, end))
        .collect();
    let keys = crate::cascade::ranges(editor.text());
    let mut out = Vec::new();
    let mut line_start = 0usize;
    while line_start <= chars.len() {
        let line_end = chars[line_start..]
            .iter()
            .position(|value| *value == '\n')
            .map_or(chars.len(), |index| line_start + index);
        let spans = line_spans(
            &chars[line_start..line_end],
            line_start,
            (cursor, caret),
            selection,
            (&cmds, &pastes, &keys),
            theme,
        );
        let mut wrapped = wrap_spans(&spans, available);
        if wrapped.is_empty() {
            wrapped.push(Line::default());
        }
        out.push((line_start, wrapped));
        if line_end >= chars.len() {
            break;
        }
        line_start = line_end + 1;
    }
    (chars, out)
}

fn known_command(state: &AppState, name: &str) -> bool {
    state
        .catalog
        .commands
        .items
        .iter()
        .any(|command| command.name == name)
        || commands::find(name)
            .is_some_and(|spec| commands::available(state.unsupported, spec.name))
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

/// The ordinary composer's delivery intent, shortened to fit the border.
fn delivery_label(state: &AppState, width: u16, theme: Theme) -> Option<String> {
    let labels: Vec<String> = if state.composer.mode() == Mode::Shell {
        state.active_session()?;
        vec!["Enter: shell command".into(), "shell".into()]
    } else if plasma_tui_core::slash::draft_is_command(state) {
        return None;
    } else if state.composer.delivery() == plasma_protocol::InputIntent::Queue {
        vec![
            format!("Delivery: queue {} /delivery steer", theme.separator()),
            "queue".into(),
        ]
    } else {
        return None;
    };
    let room = usize::from(width.saturating_sub(5));
    labels
        .into_iter()
        .find(|label| crate::layout::measure(label) <= room)
}

pub(crate) fn delivery_rule(
    state: &AppState,
    width: u16,
    theme: Theme,
    show_intent: bool,
    suggestion: Option<&str>,
) -> Line<'static> {
    use crate::layout::{rule_line, titled_rule};

    if width == 0 {
        return Line::default();
    }
    if let Some(text) = suggestion.filter(|_| width >= 20) {
        // Only trade the short label for the full one if the preview still fits.
        let hint = crate::sanitise::one_line(text);
        let reserve = (crate::layout::measure(&hint) + 8).min(usize::from(width - 10)) as u16;
        let label = show_intent
            .then(|| delivery_label(state, width - reserve, theme))
            .flatten();
        let title = label.map_or_else(
            || format!("Tab: {hint}"),
            |label| format!("{label} {} Tab: {hint}", theme.separator()),
        );
        let fitted = clip_line(Line::raw(title), width - 5, theme);
        let title: String = fitted
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        return titled_rule(&title, width, theme);
    }
    if show_intent && let Some(label) = delivery_label(state, width, theme) {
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
            PendingPhase::Steer => (theme.arrow().to_string(), TextRole::Waiting),
            PendingPhase::Queued => {
                queued += 1;
                (queued.to_string(), TextRole::Queued)
            }
        };
        let hidden = pending.len().saturating_sub(visible);
        let label = if rows == 1 && hidden > 0 {
            format!(
                "{} pending {} {}",
                pending.len(),
                theme.separator(),
                item.label
            )
        } else {
            item.label.clone()
        };
        let text = crate::sanitise::sanitise(&item.text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let attachments = if item.attachments == 0 {
            String::new()
        } else {
            format!(" {} {} attached", theme.separator(), item.attachments)
        };
        let head = format!("{mark} {label}{attachments}: ");
        let text = crate::layout::fit_end(
            &text,
            usize::from(width).saturating_sub(crate::layout::measure(&head)),
            theme.ellipsis(),
        );
        lines.push(clip_line(
            Line::from(vec![
                Span::styled(head, theme.style(role)),
                Span::styled(
                    text,
                    theme.style(TextRole::Prompt).add_modifier(Modifier::BOLD),
                ),
            ]),
            width,
            theme,
        ));
    }
    let hidden = pending.len().saturating_sub(visible);
    if hidden > 0 && usize::from(rows) > visible {
        lines.push(clip_line(
            Line::from(Span::styled(
                format!(
                    "  +{hidden} pending {} /pending for full prompts",
                    theme.separator()
                ),
                theme.style(TextRole::Dim),
            )),
            width,
            theme,
        ));
    }
    lines
}

/// The prompt rows, with the cursor and any selection drawn in place.
pub fn prompt_lines(state: &AppState, width: u16, theme: Theme) -> Vec<Line<'static>> {
    prompt_lines_focused(state, width, theme, true, true)
}

/// The prompt rows; `caret` is the blink phase, which hides only the cursor.
pub fn prompt_lines_focused(
    state: &AppState,
    width: u16,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> Vec<Line<'static>> {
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
        return vec![Line::from(spans)];
    }

    let (_, grouped) = groups(state, available, theme, focused, caret);
    let mut rows: Vec<Line<'static>> = grouped.into_iter().flat_map(|(_, rows)| rows).collect();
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
    rows
}

/// The hint in an empty composer on the home, which names where a prompt
/// starts its session.
fn placeholder(state: &AppState, room: u16, theme: Theme) -> Option<String> {
    if !state.home_visible() {
        return None;
    }
    let head = "start a new session";
    let dir = state.location.directory()?;
    let room = usize::from(room).saturating_sub(head.len() + 4);
    if room < 4 {
        return Some(head.to_string());
    }
    let dir = crate::overlays::sessions::short_dir(dir, room, theme.ellipsis());
    Some(format!("{head} in {dir}"))
}

/// What a copy takes from each prompt row `prompt_lines` draws: the width of
/// the draft text on it, without the cursor or padding, and, for a
/// row that only continues a wrapped line, the whitespace the wrap dropped
/// before it, so a copy joins the rows back into the line that was typed.
pub fn copy_rows(state: &AppState, width: u16, theme: Theme) -> Vec<CopyRow> {
    let marker_width = u16::try_from(crate::layout::measure(&marker_of(state, theme))).unwrap_or(2);
    let available = width.saturating_sub(marker_width).max(1);
    if state.composer.editor().text().is_empty() {
        return vec![CopyRow::default()];
    }
    let cursor = theme.cursor().to_string();
    let cursor_style = theme
        .style(TextRole::ComposerText)
        .add_modifier(Modifier::BOLD);
    let (chars, grouped) = groups(state, available, theme, true, true);
    let mut out = Vec::new();
    for (start, rows) in grouped {
        let end = chars[start..]
            .iter()
            .position(|value| *value == '\n')
            .map_or(chars.len(), |index| start + index);
        let line: String = chars[start..end].iter().collect();
        let graphemes: Vec<&str> = line.graphemes(true).collect();
        let mut at = 0usize;
        for (index, row) in rows.iter().enumerate() {
            let mut spans = row.spans.as_slice();
            if let Some((last, rest)) = spans.split_last()
                && last.content == cursor
                && last.style == cursor_style
            {
                spans = rest;
            }
            let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
            let gap = (index > 0).then(|| {
                let from = at.min(graphemes.len());
                let skipped = graphemes[from..]
                    .iter()
                    .take_while(|grapheme| grapheme.chars().all(char::is_whitespace))
                    .count()
                    .saturating_sub(
                        text.graphemes(true)
                            .take_while(|grapheme| grapheme.chars().all(char::is_whitespace))
                            .count(),
                    );
                at = from + skipped;
                graphemes[from..at].concat()
            });
            at += text.graphemes(true).count();
            let trailing = if index + 1 == rows.len() {
                graphemes[at.min(graphemes.len())..]
                    .iter()
                    .take_while(|grapheme| grapheme.chars().all(char::is_whitespace))
                    .copied()
                    .collect::<String>()
            } else {
                String::new()
            };
            let width = crate::layout::measure(&text) + crate::layout::measure(&trailing);
            out.push(CopyRow {
                width: u16::try_from(width).unwrap_or(u16::MAX).min(available),
                gap,
            });
        }
    }
    out
}

type Marks<'a> = (
    &'a [(usize, usize)],
    &'a [(usize, usize)],
    &'a [(usize, usize)],
);

fn line_spans(
    line: &[char],
    offset: usize,
    (cursor, caret): (usize, bool),
    selection: Option<(usize, usize)>,
    (cmds, pastes, keys): Marks<'_>,
    theme: Theme,
) -> Vec<Span<'static>> {
    let text: String = line.iter().collect();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut index = 0usize;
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
        if role == TextRole::ComposerText
            && let Some(&(from, _)) = keys.iter().find(|&&(from, to)| start >= from && start < to)
        {
            style = style
                .patch(theme.rainbow(start - from))
                .add_modifier(Modifier::BOLD);
        }
        if selected {
            style = style.add_modifier(Modifier::REVERSED);
        }
        if under_cursor && caret {
            style = style
                .add_modifier(Modifier::REVERSED)
                .add_modifier(Modifier::BOLD);
        }
        spans.push(Span::styled(grapheme.to_string(), style));
        index = end - offset;
    }
    let line_end = offset + line.len();
    if cursor == line_end {
        spans.push(Span::styled(
            if caret { theme.cursor() } else { " " }.to_string(),
            theme
                .style(TextRole::ComposerText)
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans
}

/// The popup rows. The window follows the selection and never exceeds
/// [`POPUP_ROWS`].
pub fn popup_lines(popup: &Popup, width: u16, theme: Theme) -> Vec<Line<'static>> {
    if popup.items.is_empty() {
        return vec![clip_line(
            Line::from(Span::styled("no matches", theme.style(TextRole::Faint))),
            width,
            theme,
        )];
    }
    let window = popup_window(popup.items.len(), popup.selected, POPUP_ROWS);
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
            if !item.known {
                spans.push(Span::styled(
                    format!("{} ", theme.cross()),
                    theme.style(TextRole::Failed),
                ));
            }
            // Labels and details come from the server (file paths, command
            // names and descriptions) and may carry bidi or line controls.
            spans.push(Span::styled(
                crate::sanitise::one_line(&item.label),
                theme
                    .style(match (item.known, selected) {
                        (true, true) => TextRole::FormSelected,
                        (true, false) => TextRole::Primary,
                        (false, _) => TextRole::Failed,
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
                        " {} {}",
                        theme.separator(),
                        crate::sanitise::one_line(detail)
                    ),
                    theme.style(if item.known {
                        TextRole::Faint
                    } else {
                        TextRole::Failed
                    }),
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
    fn delivery_and_suggestion_stay_visible_as_the_border_widens() {
        use super::delivery_rule;
        use crate::layout::measured;
        use crate::theme::{ColorTier, GlyphTier, Theme};
        use plasma_protocol::InputIntent;

        let mut state = AppState::default();
        let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
        state.composer.set_delivery(InputIntent::Steer);
        for width in [0, 10, 20, 63, 80] {
            let line = delivery_rule(&state, width, theme, true, None);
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
            let line = delivery_rule(&state, width, theme, true, Some("continue the work"));
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(measured(&line) <= usize::from(width), "{width}: {text}");
            assert_eq!(text.contains("queue"), width >= 10, "{width}: {text}");
            assert_eq!(text.contains("Tab:"), width >= 20, "{width}: {text}");
            assert_eq!(
                text.contains("continue the work"),
                width >= 35,
                "{width}: {text}"
            );
            assert_eq!(
                text.contains("/delivery steer"),
                width >= 63,
                "{width}: {text}"
            );
        }

        let line = delivery_rule(&state, 40, theme, false, Some("continue the work"));
        let text: String = line
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(text.contains("Tab: continue the work"));
        assert!(!text.contains("queue"));

        for draft in ["/", "//path", "/unregistered example"] {
            state.composer.set_draft(draft);
            assert_eq!(
                super::delivery_label(&state, 24, theme).as_deref(),
                Some("queue")
            );
        }
        state.composer.set_draft("/delivery steer");
        assert_eq!(super::delivery_label(&state, 80, theme), None);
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
}
