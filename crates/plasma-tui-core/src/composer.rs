//! The multiline prompt editor and its per-session drafts.
//!
//! The editor is char-indexed, and cursor movement and deletion step by
//! grapheme cluster so they never cut one. It keeps a selection anchor beside
//! the cursor. History is appended only when a prompt is submitted, so an
//! abandoned draft never pollutes it.
//!
//! Paste cleaning lives here rather than in the renderer: the core owns what a
//! prompt may contain, and the terminal layer only forwards a bracketed paste.

use crate::prompt::Outbox;
use plasma_protocol::{CommandInfo, SkillInfo};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use unicode_segmentation::UnicodeSegmentation;

/// The largest paste the editor accepts, in characters. Longer pastes are cut
/// instead of being allowed to grow the viewport without bound.
pub const PASTE_LIMIT: usize = 64 * 1024;
/// How many submitted prompts are remembered.
pub const HISTORY_LIMIT: usize = 100;
/// A paste longer than this many characters, or with more lines than
/// [`PASTE_LINES`], shows as one `[pasted text #N ...]` placeholder.
pub const PASTE_CHARS: usize = 800;
pub const PASTE_LINES: usize = 10;

const PLACEHOLDER: &str = "[pasted text #";

/// The char ranges of the paste placeholders in `text`, in order, each with
/// its paste number.
pub fn placeholders(text: &str) -> Vec<(usize, usize, u64)> {
    let chars: Vec<char> = text.chars().collect();
    let head: Vec<char> = PLACEHOLDER.chars().collect();
    let legacy_head: Vec<char> = "[Pasted text #".chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + head.len() <= chars.len() {
        if !chars[i..].starts_with(&head) && !chars[i..].starts_with(&legacy_head) {
            i += 1;
            continue;
        }
        let digits = chars[i + head.len()..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        let after = i + head.len() + digits;
        let Some(close) = chars[after..].iter().position(|c| *c == ']') else {
            break;
        };
        let tail: String = chars[after..after + close].iter().collect();
        let id: String = chars[i + head.len()..after].iter().collect();
        match id.parse::<u64>() {
            Ok(id) if valid_tail(&tail) => {
                out.push((i, after + close + 1, id));
                i = after + close + 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// ` +42 lines`, ` +1200 chars` or nothing.
fn valid_tail(tail: &str) -> bool {
    if tail.is_empty() {
        return true;
    }
    let Some(rest) = tail.strip_prefix(" +") else {
        return false;
    };
    let Some((n, unit)) = rest.split_once(' ') else {
        return false;
    };
    !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && matches!(unit, "lines" | "chars")
}

fn placeholder(id: u64, text: &str) -> String {
    let lines = text.lines().count();
    if lines > 1 {
        format!("{PLACEHOLDER}{id} +{lines} lines]")
    } else {
        format!("{PLACEHOLDER}{id} +{} chars]", text.chars().count())
    }
}

/// Whether the editor submits a prompt or a shell command.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Prompt,
    Shell,
}

/// A submitted prompt, and which surface it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submitted {
    pub client_id: String,
    pub prompt_id: String,
    pub intent: plasma_protocol::InputIntent,
    pub session_id: String,
    pub text: String,
    pub shell: bool,
    pub files: Vec<AttachedFile>,
}

/// A file picked from the `@` popup whose `@path` mention is in the prompt.
/// `start` and `end` are char offsets of the mention, `@` included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedFile {
    pub path: String,
    pub absolute: String,
    pub start: usize,
    pub end: usize,
}

/// Clean bracketed-paste content.
///
/// The bracketed-paste start and end markers are removed, carriage returns
/// normalise to newlines, every other control byte and escape sequence is
/// stripped, and the result is capped at [`PASTE_LIMIT`] characters. A paste can
/// therefore never submit, approve or launch anything.
pub fn prepare_paste(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(PASTE_LIMIT));
    let mut chars = input.chars().peekable();
    let mut written = 0usize;
    while let Some(ch) = chars.next() {
        if written >= PASTE_LIMIT {
            break;
        }
        match ch {
            '\u{1b}' => skip_escape(&mut chars),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
                written += 1;
            }
            '\n' | '\t' => {
                out.push(ch);
                written += 1;
            }
            value if is_control(value) => {}
            value => {
                out.push(value);
                written += 1;
            }
        }
    }
    out
}

/// Split a leading slash command into its name and arguments.
///
/// `None` for text that does not start a command, including `//path` and a bare
/// slash. The name never contains whitespace.
pub fn slash_command(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix('/')?;
    if rest.is_empty() || rest.starts_with('/') {
        return None;
    }
    let name = rest
        .split_once(char::is_whitespace)
        .map_or(rest, |(name, _)| name);
    let arguments = rest.get(name.len()..).unwrap_or_default().trim_start();
    Some((name, arguments))
}

/// Whether a command name is one the server advertised, ignoring case.
pub fn is_known_command(commands: &[CommandInfo], name: &str) -> bool {
    commands
        .iter()
        .any(|command| command.name.to_lowercase() == name.to_lowercase())
}

/// Whether `name` is a skill `/name` runs: one a user may invoke.
pub fn is_known_skill(skills: &[SkillInfo], name: &str) -> bool {
    skills
        .iter()
        .any(|skill| skill.user_invocable && skill.name.to_lowercase() == name.to_lowercase())
}

/// One editing cursor over the prompt text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Editor {
    text: String,
    text_revision: u64,
    /// Cursor position in characters.
    cursor: usize,
    /// The fixed end of a selection, when one is active.
    anchor: Option<usize>,
    history: Vec<String>,
    /// The history entry currently shown, newest is `len - 1`.
    history_at: Option<usize>,
    /// The draft restored when history navigation moves back past the newest.
    before_history: Option<String>,
    mode: Mode,
}

impl Editor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn toggle_shell(&mut self) {
        self.mode = match self.mode {
            Mode::Prompt => Mode::Shell,
            Mode::Shell => Mode::Prompt,
        };
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The sorted selection, or `None` when nothing is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        let start = anchor.min(self.cursor);
        let end = anchor.max(self.cursor);
        (start != end).then_some((start, end))
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection()?;
        Some(self.chars()[start..end].iter().collect())
    }

    /// Replace the text and put the cursor at the end.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.replace_text(text.into());
        self.cursor = self.char_len();
        self.anchor = None;
        self.reset_history_nav();
    }

    /// Put the cursor at a character index, clamped to the text.
    pub fn set_cursor(&mut self, cursor: usize) {
        self.cursor = cursor.min(self.char_len());
        self.anchor = None;
        self.snap(true);
    }

    /// Replace everything with empty text. History is kept.
    pub fn clear(&mut self) {
        if !self.text.is_empty() {
            self.text_revision += 1;
            self.text.clear();
        }
        self.cursor = 0;
        self.anchor = None;
        self.mode = Mode::Prompt;
        self.reset_history_nav();
    }

    /// Take the text out of the editor, leaving it empty.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        if !text.is_empty() {
            self.text_revision += 1;
        }
        self.cursor = 0;
        self.anchor = None;
        self.mode = Mode::Prompt;
        self.reset_history_nav();
        text
    }

    pub fn insert(&mut self, inserted: &str) {
        let (start, end) = self.selection().unwrap_or((self.cursor, self.cursor));
        let range = self.byte_index(start)..self.byte_index(end);
        if &self.text[range.clone()] != inserted {
            self.text_revision += 1;
            self.text.replace_range(range, inserted);
        }
        self.anchor = None;
        self.reset_history_nav();
        self.cursor = start;
        self.cursor = self.cursor.saturating_add(inserted.chars().count());
    }

    pub fn insert_char(&mut self, value: char) {
        let mut buffer = String::new();
        buffer.push(value);
        self.insert(&buffer);
    }

    pub fn insert_newline(&mut self) {
        self.insert("\n");
    }

    pub fn delete_backward(&mut self) {
        self.reset_history_nav();
        if self.delete_selection() {
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let from = self
            .spans()
            .into_iter()
            .find(|&(_, end)| end == self.cursor)
            .map_or_else(|| self.prev_boundary(self.cursor), |(start, _)| start);
        let start = self.byte_index(from);
        let end = self.byte_index(self.cursor);
        self.text_revision += 1;
        self.text.replace_range(start..end, "");
        self.cursor = from;
    }

    pub fn delete_forward(&mut self) {
        self.reset_history_nav();
        if self.delete_selection() {
            return;
        }
        if self.cursor >= self.char_len() {
            return;
        }
        let to = self
            .spans()
            .into_iter()
            .find(|&(start, _)| start == self.cursor)
            .map_or_else(|| self.next_boundary(self.cursor), |(_, end)| end);
        let start = self.byte_index(self.cursor);
        let end = self.byte_index(to);
        self.text_revision += 1;
        self.text.replace_range(start..end, "");
    }

    pub fn move_left(&mut self) {
        self.anchor = None;
        self.cursor = self.prev_boundary(self.cursor);
        self.snap(false);
    }

    pub fn move_right(&mut self) {
        self.anchor = None;
        self.cursor = self.next_boundary(self.cursor);
        self.snap(true);
    }

    /// Move to the start of the cursor's logical line.
    pub fn move_home(&mut self) {
        self.anchor = None;
        self.cursor = self.line_bounds().0;
    }

    /// Move to the end of the cursor's logical line.
    pub fn move_end(&mut self) {
        self.anchor = None;
        self.cursor = self.line_bounds().1;
    }

    /// Move one logical line up, keeping the column where possible.
    pub fn move_up(&mut self) {
        self.anchor = None;
        let (start, _) = self.line_bounds();
        if start == 0 {
            return;
        }
        let column = self.cursor - start;
        let previous_end = start - 1;
        let previous_start = self.chars()[..previous_end]
            .iter()
            .rposition(|value| *value == '\n')
            .map_or(0, |index| index + 1);
        self.cursor = self.floor_boundary((previous_start + column).min(previous_end));
        self.snap(false);
    }

    /// Move one logical line down, keeping the column where possible.
    pub fn move_down(&mut self) {
        self.anchor = None;
        let (start, end) = self.line_bounds();
        let column = self.cursor - start;
        if end >= self.char_len() {
            return;
        }
        let next_start = end + 1;
        let next_end = self.chars()[next_start..]
            .iter()
            .position(|value| *value == '\n')
            .map_or(self.char_len(), |index| next_start + index);
        self.cursor = self.floor_boundary((next_start + column).min(next_end));
        self.snap(true);
    }

    /// Extend the selection one character left.
    pub fn select_left(&mut self) {
        self.start_selection();
        self.cursor = self.prev_boundary(self.cursor);
        self.snap(false);
    }

    /// Extend the selection one character right.
    pub fn select_right(&mut self) {
        self.start_selection();
        self.cursor = self.next_boundary(self.cursor);
        self.snap(true);
    }

    /// Extend the selection one line up.
    pub fn select_up(&mut self) {
        self.select_move(Self::move_up);
    }

    /// Extend the selection one line down.
    pub fn select_down(&mut self) {
        self.select_move(Self::move_down);
    }

    /// Extend the selection to the start of the line.
    pub fn select_home(&mut self) {
        self.select_move(Self::move_home);
    }

    /// Extend the selection to the end of the line.
    pub fn select_end(&mut self) {
        self.select_move(Self::move_end);
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.char_len();
    }

    /// Delete the active selection and return whether anything was removed.
    pub fn delete_selection(&mut self) -> bool {
        let selection = self.selection();
        self.anchor = None;
        let Some((start, end)) = selection else {
            return false;
        };
        let start_byte = self.byte_index(start);
        let end_byte = self.byte_index(end);
        self.text_revision += 1;
        self.text.replace_range(start_byte..end_byte, "");
        self.cursor = start;
        true
    }

    /// Append a submitted prompt to history, skipping an immediate repeat.
    pub fn record_history(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if self.history.last().is_some_and(|last| last == text) {
            return;
        }
        self.history.push(text.to_string());
        if self.history.len() > HISTORY_LIMIT {
            self.history.remove(0);
        }
        self.reset_history_nav();
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Step to the previous submitted prompt. The draft being edited is
    /// restored when navigation returns past the newest entry.
    pub fn history_previous(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.history_at {
            None => {
                self.before_history = Some(self.text.clone());
                self.history.len().saturating_sub(1)
            }
            Some(index) => index.saturating_sub(1),
        };
        self.history_at = Some(next);
        self.replace_text(self.history[next].clone());
        self.cursor = self.char_len();
        self.anchor = None;
    }

    /// Up recalls history on the first line of the draft; on any lower line it
    /// moves the cursor. A single-line prompt is always the first line, so it
    /// behaves like a shell prompt, and a multi-line draft keeps its cursor
    /// movement until the caret reaches the top.
    pub fn move_up_or_history(&mut self) {
        if self.history_at.is_some() || self.line_bounds().0 == 0 {
            self.history_previous();
        } else {
            self.move_up();
        }
    }

    /// Down steps forward through history on the last line of the draft; on any
    /// higher line it moves the cursor. Past the newest entry it restores the
    /// draft that was being edited.
    pub fn move_down_or_history(&mut self) {
        if self.history_at.is_some() || self.line_bounds().1 >= self.char_len() {
            self.history_next();
        } else {
            self.move_down();
        }
    }

    /// Step to the next submitted prompt.
    pub fn history_next(&mut self) {
        let Some(index) = self.history_at else {
            return;
        };
        let next = index + 1;
        if next < self.history.len() {
            self.history_at = Some(next);
            self.replace_text(self.history[next].clone());
            self.cursor = self.char_len();
            self.anchor = None;
            return;
        }
        self.history_at = None;
        let draft = self.before_history.take().unwrap_or_default();
        self.replace_text(draft);
        self.cursor = self.char_len();
        self.anchor = None;
    }

    /// The draft this editor can restore for another session.
    pub fn draft(&self) -> Draft {
        Draft {
            text: self.text.clone(),
            cursor: self.cursor,
            mode: self.mode,
            anchor: self.anchor,
        }
    }

    /// Restore a draft without touching history.
    pub fn restore(&mut self, draft: Draft) {
        self.replace_text(draft.text);
        self.cursor = draft.cursor.min(self.char_len());
        self.mode = draft.mode;
        self.anchor = draft.anchor.map(|anchor| anchor.min(self.char_len()));
        self.reset_history_nav();
    }

    /// The char ranges of the paste placeholders in the text.
    fn spans(&self) -> Vec<(usize, usize)> {
        placeholders(&self.text)
            .into_iter()
            .map(|(start, end, _)| (start, end))
            .collect()
    }

    /// Move a cursor that sits inside a placeholder to its end, or to its
    /// start when moving back, so a placeholder edits as one unit.
    fn snap(&mut self, forward: bool) {
        if let Some((start, end)) = self
            .spans()
            .into_iter()
            .find(|&(start, end)| start < self.cursor && self.cursor < end)
        {
            self.cursor = if forward { end } else { start };
        }
    }

    fn start_selection(&mut self) {
        if self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
    }

    fn select_move(&mut self, movement: fn(&mut Self)) {
        let anchor = self.anchor.unwrap_or(self.cursor);
        movement(self);
        self.anchor = Some(anchor);
    }

    fn replace_text(&mut self, text: String) {
        if self.text != text {
            self.text_revision += 1;
            self.text = text;
        }
    }

    fn reset_history_nav(&mut self) {
        self.history_at = None;
        self.before_history = None;
    }

    fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    fn chars(&self) -> Vec<char> {
        self.text.chars().collect()
    }

    fn prev_boundary(&self, at: usize) -> usize {
        let mut start = 0;
        for cluster in self.text.graphemes(true) {
            let end = start + cluster.chars().count();
            if end >= at {
                return start;
            }
            start = end;
        }
        start
    }

    fn next_boundary(&self, at: usize) -> usize {
        let mut end = 0;
        for cluster in self.text.graphemes(true) {
            end += cluster.chars().count();
            if end > at {
                return end;
            }
        }
        end
    }

    fn floor_boundary(&self, at: usize) -> usize {
        let mut start = 0;
        for cluster in self.text.graphemes(true) {
            let end = start + cluster.chars().count();
            if end > at {
                return start;
            }
            start = end;
        }
        start
    }

    fn byte_index(&self, index: usize) -> usize {
        self.text
            .char_indices()
            .nth(index)
            .map_or(self.text.len(), |(byte, _)| byte)
    }

    /// The char range of the logical line the cursor sits on.
    fn line_bounds(&self) -> (usize, usize) {
        let chars = self.chars();
        let start = chars[..self.cursor.min(chars.len())]
            .iter()
            .rposition(|value| *value == '\n')
            .map_or(0, |index| index + 1);
        let end = chars[start..]
            .iter()
            .position(|value| *value == '\n')
            .map_or(chars.len(), |index| start + index);
        (start, end)
    }
}

/// One restorable prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub text: String,
    pub cursor: usize,
    pub mode: Mode,
    #[serde(default)]
    pub anchor: Option<usize>,
}

impl From<Draft> for Snapshot {
    fn from(editor: Draft) -> Self {
        Self {
            editor,
            ..Self::default()
        }
    }
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub editor: Draft,
    pub picked: Vec<(String, String)>,
    pub pastes: BTreeMap<u64, String>,
}

/// The prompt surface: the editor, per-session drafts and the outbox.
#[derive(Debug, Clone, Default)]
pub struct Composer {
    editor: Editor,
    drafts: BTreeMap<String, (Snapshot, Option<String>)>,
    revision: u64,
    /// The rejected prompt ID and editor text revision of its restored draft.
    rollback: Option<(String, u64)>,
    histories: BTreeMap<String, Vec<String>>,
    session: Option<String>,
    outbox: Outbox,
    delivery: Option<plasma_protocol::InputIntent>,
    /// Files picked from the `@` popup: relative and absolute path. Only the
    /// ones still mentioned in the text are attached on submit.
    picked: Vec<(String, String)>,
    /// The text behind each `[pasted text #N ...]` placeholder, kept while a
    /// draft or a history entry still shows it.
    pastes: BTreeMap<u64, String>,
    next_paste: u64,
}

impl Snapshot {
    pub fn is_empty(&self) -> bool {
        self.editor.is_empty()
    }

    pub fn contains_connection_credentials(&self) -> bool {
        if self.editor.mode != Mode::Prompt {
            return false;
        }
        // Only the command word is needed; don't expand an entire folded paste.
        let text = &self.editor.text;
        let offsets: Vec<_> = text
            .char_indices()
            .map(|(offset, _)| offset)
            .chain(std::iter::once(text.len()))
            .collect();
        let mut start = 0;
        let mut segments = Vec::new();
        for (from, to, id) in placeholders(text) {
            if let Some(paste) = self.pastes.get(&id) {
                segments.extend([&text[start..offsets[from]], paste.as_str()]);
                start = offsets[to];
            }
        }
        segments.push(&text[start..]);
        let mut chars = segments.into_iter().flat_map(str::chars);
        let mut token = chars.by_ref().skip_while(|c| c.is_whitespace());
        if token.next() != Some('/') {
            return false;
        }
        let name: String = token.take_while(|c| !c.is_whitespace()).take(8).collect();
        matches!(name.as_str(), "connect" | "login") && chars.any(|c| !c.is_whitespace())
    }

    pub fn valid_editor(&self) -> bool {
        let len = self.editor.text.chars().count();
        self.editor.cursor <= len
            && self.editor.anchor.is_none_or(|anchor| anchor <= len)
            && !self.editor.text.chars().any(is_control)
            && self.pastes.iter().all(|(&id, text)| {
                id < i64::MAX as u64
                    && text.chars().count() <= PASTE_LIMIT
                    && !text.chars().any(is_control)
                    && self.editor.text.contains(&placeholder(id, text))
            })
    }
}

impl Composer {
    pub fn saved_snapshot(&self, session: &str) -> Snapshot {
        self.drafts
            .get(session)
            .map(|(snapshot, _)| snapshot.clone())
            .unwrap_or_default()
    }

    pub(crate) fn recover(&mut self, snapshot: Snapshot) -> bool {
        if !self.snapshot().is_empty()
            || !snapshot.valid_editor()
            || snapshot
                .pastes
                .iter()
                .any(|(id, text)| self.pastes.get(id).is_some_and(|live| live != text))
        {
            return false;
        }
        self.restore_snapshot(snapshot);
        true
    }

    pub fn delivery(&self) -> plasma_protocol::InputIntent {
        self.delivery.unwrap_or(plasma_protocol::InputIntent::Steer)
    }

    pub fn set_delivery(&mut self, intent: plasma_protocol::InputIntent) {
        self.delivery = Some(intent);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The rejection that installed this draft, until it is edited or replaced.
    pub fn draft_rollback(&self, session: &str) -> Option<&str> {
        if self.session.as_deref() == Some(session) {
            self.rollback
                .as_ref()
                .filter(|(_, revision)| *revision == self.editor.text_revision)
                .map(|(id, _)| id.as_str())
        } else {
            self.drafts.get(session).and_then(|(_, id)| id.as_deref())
        }
    }

    pub fn clear_rollback(&mut self, session: &str, prompt_id: &str) {
        if self.draft_rollback(session) != Some(prompt_id) {
            return;
        }
        if self.session.as_deref() == Some(session) {
            let mode = self.mode();
            self.clear_draft();
            self.editor.set_mode(mode);
            self.picked.clear();
            self.rollback = None;
        } else {
            self.drafts.remove(session);
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let editor = self.editor.draft();
        let pastes = placeholders(&editor.text)
            .into_iter()
            .filter_map(|(_, _, id)| self.pastes.get(&id).map(|text| (id, text.clone())))
            .collect();
        Snapshot {
            editor,
            picked: self.picked.clone(),
            pastes,
        }
    }

    pub fn restore_snapshot(&mut self, snapshot: Snapshot) {
        self.revision += 1;
        self.rollback = None;
        self.editor.restore(snapshot.editor);
        self.picked = snapshot.picked;
        for (id, text) in snapshot.pastes {
            self.next_paste = self.next_paste.max(id);
            self.pastes.insert(id, text);
        }
    }

    pub fn draft(&self) -> &str {
        self.editor.text()
    }

    pub fn set_draft(&mut self, text: impl Into<String>) {
        self.revision += 1;
        self.editor.set_text(text);
    }

    pub fn clear_draft(&mut self) {
        self.revision += 1;
        self.editor.clear();
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut Editor {
        self.revision += 1;
        &mut self.editor
    }

    /// Insert a cleaned paste. A long one goes in as a placeholder that
    /// expands back to the paste when the prompt is sent.
    pub fn paste(&mut self, text: &str) {
        self.revision += 1;
        if text.chars().count() <= PASTE_CHARS && text.lines().count() <= PASTE_LINES {
            self.editor.insert(text);
            return;
        }
        self.next_paste += 1;
        let id = self.next_paste;
        self.editor.insert(&placeholder(id, text));
        self.pastes.insert(id, text.to_string());
    }

    /// `text` with every known placeholder replaced by its paste.
    pub fn expand(&self, text: &str) -> String {
        let marks = placeholders(text);
        if marks.is_empty() {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for (start, end, id) in marks {
            out.extend(&chars[at..start]);
            match self.pastes.get(&id) {
                Some(paste) => out.push_str(paste),
                None => out.extend(&chars[start..end]),
            }
            at = end;
        }
        out.extend(&chars[at..]);
        out
    }

    /// Drop pastes no draft or history entry shows any more.
    fn prune_pastes(&mut self) {
        if self.pastes.is_empty() {
            return;
        }
        let mut used = std::collections::BTreeSet::new();
        let texts = std::iter::once(self.editor.text())
            .chain(self.editor.history.iter().map(String::as_str))
            .chain(self.drafts.values().map(|(d, _)| d.editor.text.as_str()))
            .chain(self.histories.values().flatten().map(String::as_str));
        for text in texts {
            used.extend(placeholders(text).into_iter().map(|(_, _, id)| id));
        }
        self.pastes.retain(|id, _| used.contains(id));
    }

    pub fn mode(&self) -> Mode {
        self.editor.mode()
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.revision += 1;
        self.editor.set_mode(mode);
    }

    /// Show another session's draft. The draft being edited is saved first, so
    /// switching away and back never loses typed text.
    pub fn select_session(&mut self, session_id: &str) {
        if self.session.as_deref() == Some(session_id) {
            return;
        }
        self.deselect();
        self.revision += 1;
        self.session = Some(session_id.to_string());
        self.editor.history = self.histories.remove(session_id).unwrap_or_default();
        match self.drafts.remove(session_id) {
            Some((draft, rollback)) => {
                self.restore_snapshot(draft);
                self.rollback = rollback.map(|id| (id, self.editor.text_revision));
            }
            None => self.editor.clear(),
        }
    }

    /// Leave the current session for a fresh one. Its draft is kept for when
    /// the operator returns, and the editor starts empty.
    pub fn deselect(&mut self) {
        let Some(current) = self.session.take() else {
            return;
        };
        let rollback = self
            .rollback
            .take()
            .filter(|(_, revision)| *revision == self.editor.text_revision)
            .map(|(id, _)| id);
        self.revision += 1;
        let draft = self.snapshot();
        if draft.is_empty() {
            self.drafts.remove(&current);
        } else {
            self.drafts.insert(current.clone(), (draft, rollback));
        }
        let history = std::mem::take(&mut self.editor.history);
        if !history.is_empty() {
            self.histories.insert(current, history);
        }
        self.editor.clear();
        self.picked.clear();
    }

    /// Record a file picked from the `@` popup.
    pub fn attach_file(&mut self, path: String, absolute: String) {
        if !self.picked.iter().any(|(picked, _)| *picked == path) {
            self.revision += 1;
            self.rollback = None;
            self.picked.push((path, absolute));
        }
    }

    /// Submit the draft, returning `None` for an empty prompt. History records
    /// exactly what was submitted, and the editor is cleared synchronously.
    pub fn submit(&mut self, session_id: &str) -> Option<Submitted> {
        if self.editor.text().trim().is_empty() {
            return None;
        }
        self.revision += 1;
        let shell = self.editor.mode() == Mode::Shell;
        let shown = self.editor.take();
        self.editor.record_history(&shown);
        let text = self.expand(&shown);
        self.prune_pastes();
        let files = mentioned(&std::mem::take(&mut self.picked), &text);
        Some(self.enqueue(session_id, text, shell, files))
    }

    /// Take the draft for a shell command or a slash command, which are not
    /// admitted through the prompt outbox. History records the text.
    pub fn take_for_command(&mut self) -> Option<String> {
        if self.editor.text().trim().is_empty() {
            return None;
        }
        self.revision += 1;
        let shown = self.editor.take();
        self.editor.record_history(&shown);
        let text = self.expand(&shown);
        self.prune_pastes();
        Some(text)
    }

    /// Submit the first prompt of a created session. Picked files it mentions go with it.
    pub fn submit_text(&mut self, session_id: &str, text: String) -> Submitted {
        let files = mentioned(&self.picked, &text);
        if !files.is_empty() {
            self.revision += 1;
            self.rollback = None;
            self.picked
                .retain(|(path, _)| !files.iter().any(|file| file.path == *path));
        }
        self.submit_files(session_id, text, files)
    }

    pub(crate) fn retry(
        &mut self,
        session_id: &str,
        prompt_id: &str,
        text: String,
        files: Vec<AttachedFile>,
    ) -> Submitted {
        self.clear_rollback(session_id, prompt_id);
        self.submit_files(session_id, text, files)
    }

    fn submit_files(
        &mut self,
        session_id: &str,
        text: String,
        files: Vec<AttachedFile>,
    ) -> Submitted {
        if self.session.as_deref() == Some(session_id) {
            self.editor.record_history(&text);
        } else {
            let mut editor = Editor {
                history: self.histories.remove(session_id).unwrap_or_default(),
                ..Editor::default()
            };
            editor.record_history(&text);
            self.histories
                .insert(session_id.to_string(), editor.history);
        }
        self.enqueue(session_id, text, false, files)
    }

    fn enqueue(
        &mut self,
        session_id: &str,
        text: String,
        shell: bool,
        files: Vec<AttachedFile>,
    ) -> Submitted {
        let mut entry = self.outbox.enqueue(session_id, text, files);
        entry.intent = self.delivery();
        if let Some(pending) = self.outbox.get_mut(&entry.client_id) {
            pending.intent = entry.intent;
        }
        Submitted {
            client_id: entry.client_id,
            prompt_id: entry.prompt_id,
            intent: entry.intent,
            session_id: entry.session_id,
            text: entry.text,
            shell,
            files: entry.files,
        }
    }

    /// Acknowledge one admission. Returns `None` for an unknown (stale) ID.
    pub fn admit(&mut self, client_id: &str) -> Option<crate::prompt::OutboxEntry> {
        self.outbox.admit(client_id)
    }

    /// A saved request uses explicit recovery rather than making a second draft.
    pub fn set_draft_saved(&mut self, client_id: &str, saved: bool) {
        if let Some(entry) = self.pending_mut(client_id) {
            entry.saved_draft = saved;
        }
    }

    /// Roll back one admission. The draft is restored only when nothing new was
    /// typed after submission.
    pub fn reject(&mut self, client_id: &str) -> Option<crate::prompt::OutboxEntry> {
        let entry = self.outbox.reject(client_id)?;
        if entry.saved_draft {
            return Some(entry);
        }
        if self.session.as_deref() == Some(&entry.session_id) {
            if self.snapshot().is_empty() {
                self.revision += 1;
                self.editor.set_text(entry.text.clone());
                self.rollback = Some((entry.prompt_id.clone(), self.editor.text_revision));
                self.picked = entry
                    .files
                    .iter()
                    .map(|file| (file.path.clone(), file.absolute.clone()))
                    .collect();
            }
        } else {
            self.drafts
                .entry(entry.session_id.clone())
                .or_insert_with(|| {
                    (
                        Snapshot {
                            editor: Draft {
                                text: entry.text.clone(),
                                cursor: entry.text.chars().count(),
                                mode: Mode::Prompt,
                                ..Draft::default()
                            },
                            picked: entry
                                .files
                                .iter()
                                .map(|file| (file.path.clone(), file.absolute.clone()))
                                .collect(),
                            ..Snapshot::default()
                        },
                        Some(entry.prompt_id.clone()),
                    )
                });
        }
        Some(entry)
    }

    /// Set the tag that makes this process's prompt ids unique.
    pub fn set_process(&mut self, process: String) {
        self.outbox.set_process(process);
    }

    pub(crate) fn pending_mut(
        &mut self,
        client_id: &str,
    ) -> Option<&mut crate::prompt::OutboxEntry> {
        self.outbox.get_mut(client_id)
    }

    pub fn pending(&self) -> impl Iterator<Item = &crate::prompt::OutboxEntry> {
        self.outbox.pending()
    }

    pub fn outbox_len(&self) -> usize {
        self.outbox.len()
    }
}

/// The picked files whose `@path` token is in `text`, with its char offsets.
/// A token ends at whitespace, so `@src/a.rs` does not match `@src/a.rsx`.
fn mentioned(picked: &[(String, String)], text: &str) -> Vec<AttachedFile> {
    picked
        .iter()
        .filter_map(|(path, absolute)| {
            let token = format!("@{path}");
            let byte = text.match_indices(&token).find_map(|(byte, _)| {
                let end = byte + token.len();
                let ends = text[end..].chars().next().is_none_or(char::is_whitespace);
                let starts = text[..byte]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace);
                (starts && ends).then_some(byte)
            })?;
            let start = text[..byte].chars().count();
            Some(AttachedFile {
                path: path.clone(),
                absolute: absolute.clone(),
                start,
                end: start + token.chars().count(),
            })
        })
        .collect()
}

/// C0 (except newline and tab), DEL, C1 and the Unicode bidi controls, which
/// could reorder a pasted command on a terminal that applies bidi.
fn is_control(value: char) -> bool {
    let code = u32::from(value);
    (code < 0x20 && value != '\n' && value != '\t')
        || code == 0x7f
        || (0x80..=0x9f).contains(&code)
        || matches!(
            value,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// Consume one escape sequence, leaving the iterator after it. OSC, DCS, SOS,
/// PM and APC end at BEL or ST; CSI ends at its final byte. Any other escape is
/// dropped.
fn skip_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    let Some(kind) = chars.peek().copied() else {
        return;
    };
    if kind == '[' {
        chars.next();
        for next in chars.by_ref() {
            if (0x40..=0x7e).contains(&u32::from(next)) {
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
