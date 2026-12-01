//! Key handling for the inline client and its fixed input precedence.
//!
//! One rule decides who owns a key: the completion popup, then the request
//! zone, then a running turn, then the draft. A chord prefix is resolved before
//! any surface sees the key so `ctrl+x t` is never mistaken for typing.

use plasma_tui_core::{CliConfig, KeybindValue};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

/// One key binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chord {
    /// The id is bound to nothing in this client.
    None,
    /// A control-modified key.
    Ctrl(KeyCode),
    /// A two-key sequence: a control prefix and a plain key.
    Sequence(KeyCode, KeyCode),
    /// An unmodified key inside one surface.
    Plain(KeyCode),
}

impl Chord {
    fn starts(self, key: KeyEvent) -> bool {
        match self {
            Self::None | Self::Plain(_) | Self::Ctrl(_) => false,
            Self::Sequence(first, _) => is_ctrl(key, first),
        }
    }

    fn sequence_prefix(self) -> Option<KeyCode> {
        match self {
            Self::Sequence(first, _) => Some(first),
            Self::None | Self::Ctrl(_) | Self::Plain(_) => None,
        }
    }

    fn matches_direct(self, key: KeyEvent) -> bool {
        !matches!(self, Self::Sequence(..)) && self.completes(key)
    }

    fn completes(self, key: KeyEvent) -> bool {
        match self {
            Self::None => false,
            Self::Ctrl(code) => is_ctrl(key, code),
            Self::Sequence(_, second) => {
                // Terminals disagree about shifted letters: some send `t` with
                // SHIFT, others send `T`. A sequence accepts both spellings.
                let same = key.code == second
                    || match (key.code, second) {
                        (KeyCode::Char(left), KeyCode::Char(right)) => {
                            left.eq_ignore_ascii_case(&right)
                        }
                        _ => false,
                    };
                same && !key.modifiers.contains(KeyModifiers::CONTROL)
            }
            Self::Plain(code) => key.code == code && plain(key),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyMap {
    pub reasoning: Chord,
    pub reemit: Chord,
    pub agents: Chord,
    pub interrupt: Chord,
    pub sessions: Chord,
    pub models: Chord,
    pub palette: Chord,
    pub help: Chord,
    pub retry: Chord,
    /// Expand every tool call of the transcript, or fold them back.
    pub expand: Chord,
    /// Scroll the fullscreen transcript one page toward older rows.
    pub page_up: Chord,
    /// Scroll the fullscreen transcript one page toward newer rows.
    pub page_down: Chord,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self {
            reasoning: Chord::Sequence(KeyCode::Char('x'), KeyCode::Char('t')),
            reemit: Chord::Ctrl(KeyCode::Char('l')),
            agents: Chord::Ctrl(KeyCode::Char('a')),
            interrupt: Chord::Plain(KeyCode::Esc),
            sessions: Chord::Ctrl(KeyCode::Char('s')),
            // Not ctrl+m: without the Kitty protocol it is the same byte as
            // enter, so the advertised chord would submit the draft.
            models: Chord::Ctrl(KeyCode::Char('t')),
            palette: Chord::Ctrl(KeyCode::Char('p')),
            help: Chord::Ctrl(KeyCode::Char('g')),
            retry: Chord::Ctrl(KeyCode::Char('r')),
            expand: Chord::Ctrl(KeyCode::Char('o')),
            page_up: Chord::Plain(KeyCode::PageUp),
            page_down: Chord::Plain(KeyCode::PageDown),
        }
    }
}

/// One keymap field, so the id table stays a value instead of a match.
type Field = fn(&mut KeyMap) -> &mut Chord;

/// Rebindable `[tui.keybinds]` ids; unrecognized ids are ignored.
const BINDINGS: &[(&str, Field)] = &[
    ("session.toggle.thinking", |map| &mut map.reasoning),
    ("agents.focus", |map| &mut map.agents),
    ("session.interrupt", |map| &mut map.interrupt),
    ("session.list", |map| &mut map.sessions),
    ("model.list", |map| &mut map.models),
    ("command.palette.show", |map| &mut map.palette),
    ("help.show", |map| &mut map.help),
    ("session.retry", |map| &mut map.retry),
    ("transcript.expand", |map| &mut map.expand),
    ("session.page.up", |map| &mut map.page_up),
    ("session.page.down", |map| &mut map.page_down),
];

impl Chord {
    /// The chord in the CLI's spelling, empty when unbound.
    pub fn label(self) -> String {
        match self {
            Self::None => String::new(),
            Self::Ctrl(code) => format!("ctrl+{}", code_label(code)),
            Self::Sequence(first, second) => {
                format!("ctrl+{} {}", code_label(first), code_label(second))
            }
            Self::Plain(code) => code_label(code),
        }
    }
}

fn code_label(code: KeyCode) -> String {
    match code {
        KeyCode::Char(value) => value.to_string(),
        KeyCode::F(number) => format!("f{number}"),
        KeyCode::PageUp => "pageup".to_string(),
        KeyCode::PageDown => "pagedown".to_string(),
        KeyCode::Enter => "enter".to_string(),
        KeyCode::Esc => "esc".to_string(),
        KeyCode::Tab => "tab".to_string(),
        KeyCode::Home => "home".to_string(),
        KeyCode::End => "end".to_string(),
        other => format!("{other:?}").to_lowercase(),
    }
}

impl KeyMap {
    /// The live chord of every keybind id this client binds, for the help
    /// sheet and the settings list.
    pub fn labels(&self) -> std::collections::BTreeMap<String, String> {
        let mut map = *self;
        BINDINGS
            .iter()
            .map(|(id, field)| ((*id).to_string(), field(&mut map).label()))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeybindError {
    pub chord: String,
    pub modifier: String,
}

impl std::fmt::Display for KeybindError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unsupported key modifier {:?} in {:?}",
            self.modifier, self.chord
        )
    }
}

impl std::error::Error for KeybindError {}

impl KeyMap {
    /// Apply `[tui.keybinds]` overrides over the defaults. Unrecognized ids are
    /// ignored; `"none"` or `false` unbinds the default.
    pub fn from_config(config: &CliConfig) -> Result<Self, KeybindError> {
        let mut map = Self::default();
        let leader = config
            .chord("leader")
            .map(parse_single_chord)
            .transpose()?
            .flatten()
            .filter(|chord| !matches!(chord, Chord::None))
            .unwrap_or(Chord::Ctrl(KeyCode::Char('x')));
        for &(id, field) in BINDINGS {
            let Some(value) = config.keybind(id) else {
                continue;
            };
            let mut binding = None;
            if let KeybindValue::Chords(chords) = value {
                for chord in chords {
                    binding = binding.or(parse_chord(chord, leader)?);
                }
            }
            *field(&mut map) = binding.unwrap_or(Chord::None);
        }
        Ok(map)
    }
}

/// Which surface owns input right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyContext {
    /// A slash or `@` popup is open.
    pub popup: bool,
    /// The open popup lists slash commands: Tab completes, Enter submits.
    pub slash_popup: bool,
    /// An overlay is on top of the stack.
    pub overlay: bool,
    /// The top overlay takes `←` `→`: `/settings`.
    pub sideways: bool,
    /// A form owns the request zone.
    pub form: bool,
    /// The request appeared moments ago or the operator is still typing: only
    /// escape and ctrl+c reach it, and draft-editing keys still edit the draft.
    pub guard: bool,
    /// The active session has a turn in flight.
    pub running: bool,
    /// The agent panel has keyboard focus, so escape leaves it, enter opens
    /// the focused row, and `x` and `X` stop agents.
    pub agents: bool,
    pub draft_empty: bool,
    /// The editor is in shell mode.
    pub shell: bool,
    /// A stop waits for its answer: the next key gives it.
    pub stop_ask: bool,
    /// The home is showing with an empty draft and rows to select: tab and
    /// the arrows move a selection.
    pub home: bool,
    /// A home row is selected: enter opens it and escape drops it.
    pub home_selected: bool,
    /// The home is showing with an empty draft: escape returns to the conversation.
    pub home_shown: bool,
}

impl KeyContext {
    /// No popup, request, overlay or running turn; the draft is empty.
    pub fn idle() -> Self {
        Self {
            draft_empty: true,
            ..Self::default()
        }
    }
}

/// What a key asks the runtime to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Interrupt,
    ClearDraft,
    Submit,
    Newline,
    ToggleReasoning,
    Reemit,
    RetryRejected,
    ToggleExpand,
    ToggleShell,
    OpenChild,
    /// Move the home's selection by one row.
    HomeMove(isize),
    /// Open the selected home row.
    HomeOpen,
    /// Drop the home's selection.
    HomeClear,
    OpenAgents,
    OpenSessions,
    OpenModels,
    OpenPalette,
    OpenHelp,
    /// Ask to stop the selected agent of the panel.
    StopAgent,
    /// Ask to stop every running agent of the panel.
    StopAgents,
    /// The answer to a stop question; only `y` says yes.
    StopAnswer(bool),
    Back,
    Up,
    Down,
    ScrollUp,
    ScrollDown,
    /// Page the fullscreen transcript toward older rows.
    TranscriptPageUp,
    /// Page the fullscreen transcript toward newer rows.
    TranscriptPageDown,
    Left,
    Right,
    Home,
    End,
    SelectLeft,
    SelectRight,
    SelectUp,
    SelectDown,
    SelectHome,
    SelectEnd,
    SelectAll,
    DeleteBackward,
    DeleteForward,
    Insert(char),
    PopupAccept,
    PopupDismiss,
    PopupPrevious,
    PopupNext,
    FormNext,
    FormPrevious,
    FormSubmit,
    FormCancel,
    /// Space on the focused field: toggle, pick an option or type a space.
    FormToggle,
    /// Move the highlighted option of the focused field.
    FormOption(isize),
    /// A digit on a form: pick that numbered choice of the focused field, 0
    /// dismisses a choice, and free text types the digit.
    FormChoose(u8),
    OverlayAccept,
    OverlayScope,
    Sideways(isize),
    HistoryPrevious,
    HistoryNext,
}

/// The prefix state of a chord.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyState {
    prefix: Option<KeyCode>,
}

impl KeyState {
    /// Map one key press with the idle context. Kept for the plain bindings.
    pub fn handle(&mut self, key: KeyEvent, map: &KeyMap) -> Option<Action> {
        self.dispatch(key, map, &KeyContext::idle())
    }

    /// Map one key press under the fixed ownership order.
    pub fn dispatch(
        &mut self,
        key: KeyEvent,
        map: &KeyMap,
        context: &KeyContext,
    ) -> Option<Action> {
        match key.kind {
            KeyEventKind::Press => {}
            KeyEventKind::Repeat if repeatable_key(key) => {}
            KeyEventKind::Release | KeyEventKind::Repeat => return None,
        }
        if let Some(first) = self.prefix.take() {
            return complete_sequence(first, key, map, context);
        }
        if let Some(first) = start_sequence(key, map, context) {
            self.prefix = Some(first);
            return None;
        }
        if map.reasoning.matches_direct(key) {
            return Some(Action::ToggleReasoning);
        }

        // 1. The completion popup owns every key while it is open.
        if context.popup {
            if context.slash_popup && key.code == KeyCode::Enter && key.modifiers.is_empty() {
                return Some(Action::Submit);
            }
            return popup_key(key);
        }
        // 2. A focused agents panel leaves focus on Escape without disturbing
        //    forms, overlays or a running turn (unless answering a stop prompt).
        if context.agents && !context.stop_ask && key.code == KeyCode::Esc {
            return Some(Action::Back);
        }
        // 3. A pending form owns the request zone; the draft is untouched.
        if context.guard && context.form && !aborts(key) {
            return held_key(key, map, context);
        }
        if context.form {
            return form_key(key);
        }
        // 3b. A pending stop confirmation owns the next key even over `/tasks`.
        if context.stop_ask {
            return Some(Action::StopAnswer(
                key.code == KeyCode::Char('y') && plain(key),
            ));
        }
        // 4. An overlay owns navigation and filtering.
        if context.overlay {
            return overlay_key(key, context.sideways);
        }
        // 5. The transcript, a running turn and finally the draft.
        global_key(key, map, context)
    }

    /// Whether a chord prefix is waiting for its second key.
    pub fn pending(&self) -> bool {
        self.prefix.is_some()
    }

    /// Drop a pending prefix, for example when a resize interleaves.
    pub fn cancel(&mut self) {
        self.prefix = None;
    }
}

fn repeatable_key(key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Backspace
        | KeyCode::Delete
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Up
        | KeyCode::Down
        | KeyCode::PageUp
        | KeyCode::PageDown => true,
        KeyCode::Char(_) => {
            key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT || is_altgr_char(key)
        }
        _ => false,
    }
}

fn sequence_bindings(map: &KeyMap, context: &KeyContext) -> [(Chord, Option<Action>); 12] {
    [
        (map.reasoning, Some(Action::ToggleReasoning)),
        (map.interrupt, context.running.then_some(Action::Interrupt)),
        (map.reemit, Some(Action::Reemit)),
        (map.agents, Some(Action::OpenAgents)),
        (map.sessions, Some(Action::OpenSessions)),
        (map.models, Some(Action::OpenModels)),
        (map.palette, Some(Action::OpenPalette)),
        (map.help, Some(Action::OpenHelp)),
        (map.retry, Some(Action::RetryRejected)),
        (map.expand, Some(Action::ToggleExpand)),
        (map.page_up, Some(Action::TranscriptPageUp)),
        (map.page_down, Some(Action::TranscriptPageDown)),
    ]
}

fn start_sequence(key: KeyEvent, map: &KeyMap, context: &KeyContext) -> Option<KeyCode> {
    sequence_bindings(map, context)
        .into_iter()
        .find_map(|(chord, action)| {
            action?;
            chord.starts(key).then(|| chord.sequence_prefix()).flatten()
        })
}

fn complete_sequence(
    first: KeyCode,
    key: KeyEvent,
    map: &KeyMap,
    context: &KeyContext,
) -> Option<Action> {
    sequence_bindings(map, context)
        .into_iter()
        .find_map(|(chord, action)| {
            let action = action?;
            (chord.sequence_prefix() == Some(first) && chord.completes(key)).then_some(action)
        })
}

/// Clean bracketed-paste content. The terminator and every control byte are
/// stripped, so a paste can never submit, approve or launch anything.
fn popup_key(key: KeyEvent) -> Option<Action> {
    match key.code {
        KeyCode::Esc => Some(Action::PopupDismiss),
        KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => Some(Action::ClearDraft),
        KeyCode::Enter | KeyCode::Tab => Some(Action::PopupAccept),
        KeyCode::Up => Some(Action::PopupPrevious),
        KeyCode::Down => Some(Action::PopupNext),
        KeyCode::Left => Some(Action::Left),
        KeyCode::Right => Some(Action::Right),
        KeyCode::Home => Some(Action::Home),
        KeyCode::End => Some(Action::End),
        KeyCode::Backspace => Some(Action::DeleteBackward),
        KeyCode::Delete => Some(Action::DeleteForward),
        KeyCode::Char('a') if key.modifiers == KeyModifiers::CONTROL => Some(Action::SelectAll),
        KeyCode::Char(value) if plain(key) => Some(Action::Insert(value)),
        _ => None,
    }
}

fn held_key(key: KeyEvent, map: &KeyMap, context: &KeyContext) -> Option<Action> {
    match global_key(key, map, context)? {
        Action::OpenHelp => match key.code {
            KeyCode::Char(value) if plain(key) => Some(Action::Insert(value)),
            _ => None,
        },
        action @ (Action::Insert(_)
        | Action::Newline
        | Action::ToggleShell
        | Action::DeleteBackward
        | Action::DeleteForward
        | Action::Left
        | Action::Right
        | Action::Home
        | Action::End
        | Action::SelectLeft
        | Action::SelectRight
        | Action::SelectUp
        | Action::SelectDown
        | Action::SelectHome
        | Action::SelectEnd
        | Action::SelectAll) => Some(action),
        _ => None,
    }
}

fn aborts(key: KeyEvent) -> bool {
    key.code == KeyCode::Esc || is_ctrl(key, KeyCode::Char('c'))
}

fn form_key(key: KeyEvent) -> Option<Action> {
    if aborts(key) {
        return Some(Action::FormCancel);
    }
    match key.code {
        KeyCode::Enter => Some(Action::FormSubmit),
        KeyCode::Tab => Some(Action::FormNext),
        KeyCode::BackTab => Some(Action::FormPrevious),
        KeyCode::Up => Some(Action::FormOption(-1)),
        KeyCode::Down => Some(Action::FormOption(1)),
        KeyCode::Left => Some(Action::FormPrevious),
        KeyCode::Right => Some(Action::FormNext),
        KeyCode::Backspace => Some(Action::DeleteBackward),
        KeyCode::Char(' ') if plain(key) => Some(Action::FormToggle),
        KeyCode::Char(value @ '0'..='9') if plain(key) => {
            u8::try_from(u32::from(value) - u32::from('0'))
                .ok()
                .map(Action::FormChoose)
        }
        KeyCode::Char(value) if plain(key) => Some(Action::Insert(value)),
        _ => None,
    }
}

fn overlay_key(key: KeyEvent, sideways: bool) -> Option<Action> {
    if is_ctrl(key, KeyCode::Char('c')) {
        return Some(Action::Back);
    }
    match key.code {
        KeyCode::Esc => Some(Action::Back),
        KeyCode::Left | KeyCode::BackTab if sideways => Some(Action::Sideways(-1)),
        KeyCode::Right | KeyCode::Tab if sideways => Some(Action::Sideways(1)),
        KeyCode::Enter => Some(Action::OverlayAccept),
        KeyCode::Tab => Some(Action::OverlayScope),
        KeyCode::Up => Some(Action::Up),
        KeyCode::Down => Some(Action::Down),
        KeyCode::PageUp => Some(Action::ScrollUp),
        KeyCode::PageDown => Some(Action::ScrollDown),
        KeyCode::Backspace => Some(Action::DeleteBackward),
        KeyCode::Char(value) if plain(key) => Some(Action::Insert(value)),
        _ => None,
    }
}

fn global_key(key: KeyEvent, map: &KeyMap, context: &KeyContext) -> Option<Action> {
    if context.stop_ask {
        return Some(Action::StopAnswer(
            key.code == KeyCode::Char('y') && plain(key),
        ));
    }
    if is_ctrl(key, KeyCode::Char('c')) {
        return Some(Action::ClearDraft);
    }
    if let Some(action) = home_key(key, context) {
        return Some(action);
    }
    if context.running && map.interrupt.matches_direct(key) {
        return Some(Action::Interrupt);
    }
    if key.code == KeyCode::Esc {
        if context.shell && context.draft_empty {
            return Some(Action::ToggleShell);
        }
        return Some(Action::Back);
    }
    if map.page_up.matches_direct(key) {
        return Some(Action::TranscriptPageUp);
    }
    if map.page_down.matches_direct(key) {
        return Some(Action::TranscriptPageDown);
    }
    if key.code == KeyCode::Enter {
        if key
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT)
        {
            return Some(Action::Newline);
        }
        if context.agents || context.draft_empty {
            return Some(Action::OpenChild);
        }
        return Some(Action::Submit);
    }
    if is_ctrl(key, KeyCode::Char('j')) {
        return Some(Action::Newline);
    }
    // Windows reports AltGr international characters (`@`, `{`, `}`, `[`, `]`,
    // `\`, `|`, `~`, `€`) as `CONTROL | ALT` + printable `Char`.
    if is_altgr_char(key)
        && let KeyCode::Char(value) = key.code
    {
        return Some(Action::Insert(value));
    }
    if key.modifiers.contains(KeyModifiers::ALT) {
        return match key.code {
            KeyCode::Up => Some(Action::HistoryPrevious),
            KeyCode::Down => Some(Action::HistoryNext),
            _ => None,
        };
    }
    if key.modifiers == KeyModifiers::CONTROL
        && key.code == KeyCode::Char('a')
        && !context.draft_empty
    {
        return Some(Action::SelectAll);
    }
    if let Some(action) = bound_key(key, map) {
        return Some(action);
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        if is_ctrl(key, KeyCode::Char('u')) {
            return Some(Action::ClearDraft);
        }
        return None;
    }
    if key.modifiers.contains(KeyModifiers::SHIFT) {
        return match key.code {
            KeyCode::Left => Some(Action::SelectLeft),
            KeyCode::Right => Some(Action::SelectRight),
            KeyCode::Up => Some(Action::SelectUp),
            KeyCode::Down => Some(Action::SelectDown),
            KeyCode::Home => Some(Action::SelectHome),
            KeyCode::End => Some(Action::SelectEnd),
            KeyCode::Char('?') if context.draft_empty => Some(Action::OpenHelp),
            KeyCode::Char('!') if context.draft_empty => Some(Action::ToggleShell),
            KeyCode::Char('X') if context.agents => Some(Action::StopAgents),
            KeyCode::Char(value) => Some(Action::Insert(value)),
            _ => None,
        };
    }
    match key.code {
        KeyCode::Char('x') if context.agents => Some(Action::StopAgent),
        KeyCode::Up => Some(Action::Up),
        KeyCode::Down => Some(Action::Down),
        KeyCode::Left => Some(Action::Left),
        KeyCode::Right => Some(Action::Right),
        KeyCode::Home => Some(Action::Home),
        KeyCode::End => Some(Action::End),
        KeyCode::Backspace => Some(Action::DeleteBackward),
        KeyCode::Delete => Some(Action::DeleteForward),
        KeyCode::Tab => Some(Action::Insert('\t')),
        KeyCode::Char('!') if context.draft_empty => Some(Action::ToggleShell),
        KeyCode::Char('?') if context.draft_empty => Some(Action::OpenHelp),
        KeyCode::Char(value) => Some(Action::Insert(value)),
        KeyCode::F(1) => Some(Action::OpenHelp),
        _ => None,
    }
}

/// The home's own keys: a selection over its rows while the draft is empty.
fn home_key(key: KeyEvent, context: &KeyContext) -> Option<Action> {
    if (context.home_shown || context.home_selected)
        && key.code == KeyCode::Esc
        && key.modifiers.is_empty()
    {
        return Some(Action::HomeClear);
    }
    if !context.home
        || key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    {
        return None;
    }
    match key.code {
        KeyCode::Tab | KeyCode::Down => Some(Action::HomeMove(1)),
        KeyCode::BackTab | KeyCode::Up => Some(Action::HomeMove(-1)),
        KeyCode::Enter if context.home_selected && key.modifiers.is_empty() => {
            Some(Action::HomeOpen)
        }
        _ => None,
    }
}

fn bound_key(key: KeyEvent, map: &KeyMap) -> Option<Action> {
    if map.reemit.matches_direct(key) {
        return Some(Action::Reemit);
    }
    if map.agents.matches_direct(key) {
        return Some(Action::OpenAgents);
    }
    if map.sessions.matches_direct(key) {
        return Some(Action::OpenSessions);
    }
    if map.models.matches_direct(key) {
        return Some(Action::OpenModels);
    }
    if map.palette.matches_direct(key) {
        return Some(Action::OpenPalette);
    }
    if map.help.matches_direct(key) {
        return Some(Action::OpenHelp);
    }
    if map.retry.matches_direct(key) {
        return Some(Action::RetryRejected);
    }
    if map.expand.matches_direct(key) {
        return Some(Action::ToggleExpand);
    }
    None
}

fn is_altgr_char(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char(c) if !c.is_control())
        && key.modifiers.contains(KeyModifiers::CONTROL)
        && key.modifiers.contains(KeyModifiers::ALT)
}

fn plain(key: KeyEvent) -> bool {
    is_altgr_char(key)
        || !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

fn is_ctrl(key: KeyEvent, code: KeyCode) -> bool {
    key.code == code && key.modifiers.contains(KeyModifiers::CONTROL)
}

/// Parse one chord in the CLI's spelling: `ctrl+p`, `f1`, `<leader>shift+t`.
///
/// A chord the client cannot express is dropped rather than approximated;
/// unsupported modifier words return an error.
fn parse_chord(text: &str, leader: Chord) -> Result<Option<Chord>, KeybindError> {
    let text = text.trim();
    let Some(rest) = text.strip_prefix("<leader>") else {
        return parse_single_chord(text);
    };
    let second = parse_single_chord(rest)?;
    let first = match leader {
        Chord::Ctrl(code) | Chord::Sequence(code, _) => code,
        Chord::None | Chord::Plain(_) => return Ok(None),
    };
    Ok(match second {
        // A second chord with a control modifier cannot be expressed by a
        // sequence; it is dropped rather than silently bound to something else.
        Some(Chord::Plain(code)) => Some(Chord::Sequence(first, code)),
        _ => None,
    })
}

fn parse_single_chord(text: &str) -> Result<Option<Chord>, KeybindError> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let mut parts: Vec<&str> = text.split('+').collect();
    let Some(key) = parts.pop() else {
        return Ok(None);
    };
    let modifiers = parts;
    for modifier in &modifiers {
        if !["ctrl", "control", "shift"]
            .iter()
            .any(|supported| modifier.eq_ignore_ascii_case(supported))
        {
            return Err(KeybindError {
                chord: text.to_string(),
                modifier: (*modifier).to_string(),
            });
        }
    }
    let Some(mut code) = parse_key(key) else {
        return Ok(None);
    };
    let control = modifiers.iter().any(|modifier| {
        modifier.eq_ignore_ascii_case("ctrl") || modifier.eq_ignore_ascii_case("control")
    });
    let shift = modifiers
        .iter()
        .any(|modifier| modifier.eq_ignore_ascii_case("shift"));
    if shift
        && let KeyCode::Char(value) = code
        && value.is_ascii_lowercase()
    {
        code = KeyCode::Char(value.to_ascii_uppercase());
    }
    if control {
        return Ok(Some(Chord::Ctrl(code)));
    }
    Ok(Some(Chord::Plain(code)))
}

fn parse_key(name: &str) -> Option<KeyCode> {
    let name = name.trim();
    let lowered = name.to_ascii_lowercase();
    let code = match lowered.as_str() {
        "escape" | "esc" => KeyCode::Esc,
        "return" | "enter" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "space" => KeyCode::Char(' '),
        "backspace" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "insert" | "ins" => KeyCode::Insert,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" | "page_up" => KeyCode::PageUp,
        "pagedown" | "page_down" => KeyCode::PageDown,
        _ => {
            if let Some(number) = lowered.strip_prefix('f')
                && let Ok(number) = number.parse::<u8>()
                && (1..=24).contains(&number)
            {
                return Some(KeyCode::F(number));
            }
            let mut chars = name.chars();
            let value = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            KeyCode::Char(value)
        }
    };
    Some(code)
}
