//! Key handling for the inline client and its fixed input precedence.
//!
//! One rule decides who owns a key: the completion popup, then the request
//! zone, then a running turn, then the draft. A chord prefix is resolved before
//! any surface sees the key so `ctrl+x t` is never mistaken for typing.

use plasma_tui_core::{CliConfig, KeybindValue, prepare_paste};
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

/// The rebindable chord set. The CLI's keybind manifest is the source of truth
/// for the ids; this unit fixes the defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyMap {
    pub reasoning: Chord,
    pub reemit: Chord,
    pub agents: Chord,
    pub interrupt: Chord,
    /// Move the running foreground tools of this session to the background.
    pub background: Chord,
    pub sessions: Chord,
    pub models: Chord,
    pub palette: Chord,
    pub workflows: Chord,
    pub help: Chord,
    pub retry: Chord,
    /// Expand every tool call of the transcript, or fold them back.
    pub expand: Chord,
    /// Progress-view pause or resume.
    pub workflow_pause: Chord,
    /// Stop the selected run.
    pub workflow_stop: Chord,
    /// Restart the selected agent.
    pub workflow_restart: Chord,
    /// Open the save dialog.
    pub workflow_save: Chord,
    /// Cycle the status filter.
    pub workflow_filter: Chord,
    /// Open the saved approvals.
    pub workflow_approvals: Chord,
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
            background: Chord::Ctrl(KeyCode::Char('b')),
            sessions: Chord::Ctrl(KeyCode::Char('s')),
            // Not ctrl+m: without the Kitty protocol it is the same byte as
            // enter, so the advertised chord would submit the draft.
            models: Chord::Ctrl(KeyCode::Char('t')),
            palette: Chord::Ctrl(KeyCode::Char('p')),
            workflows: Chord::Ctrl(KeyCode::Char('w')),
            help: Chord::Ctrl(KeyCode::Char('g')),
            retry: Chord::Ctrl(KeyCode::Char('r')),
            expand: Chord::Ctrl(KeyCode::Char('o')),
            workflow_pause: Chord::Plain(KeyCode::Char('p')),
            workflow_stop: Chord::Plain(KeyCode::Char('x')),
            workflow_restart: Chord::Plain(KeyCode::Char('r')),
            workflow_save: Chord::Plain(KeyCode::Char('s')),
            workflow_filter: Chord::Plain(KeyCode::Char('f')),
            workflow_approvals: Chord::Plain(KeyCode::Char('a')),
            page_up: Chord::Plain(KeyCode::PageUp),
            page_down: Chord::Plain(KeyCode::PageDown),
        }
    }
}

/// One keymap field, so the id table stays a value instead of a match.
type Field = fn(&mut KeyMap) -> &mut Chord;

/// The `[tui.keybinds]` ids that rebind this client. Everything else, including
/// ids the old renderer retired, parses but never reaches the keymap.
const BINDINGS: &[(&str, Field)] = &[
    ("session.toggle.thinking", |map| &mut map.reasoning),
    ("agents.focus", |map| &mut map.agents),
    ("session.interrupt", |map| &mut map.interrupt),
    ("session.background", |map| &mut map.background),
    ("session.list", |map| &mut map.sessions),
    ("model.list", |map| &mut map.models),
    ("command.palette.show", |map| &mut map.palette),
    ("workflow.list", |map| &mut map.workflows),
    ("help.show", |map| &mut map.help),
    ("session.retry", |map| &mut map.retry),
    ("transcript.expand", |map| &mut map.expand),
    ("workflow.pause", |map| &mut map.workflow_pause),
    ("workflow.stop", |map| &mut map.workflow_stop),
    ("workflow.restart", |map| &mut map.workflow_restart),
    ("workflow.save", |map| &mut map.workflow_save),
    ("workflow.filter", |map| &mut map.workflow_filter),
    ("workflow.approvals", |map| &mut map.workflow_approvals),
    ("session.page.up", |map| &mut map.page_up),
    ("session.page.down", |map| &mut map.page_down),
];

/// The `[tui.keybinds]` ids this client reads, in table order.
pub fn bound_ids() -> Vec<&'static str> {
    BINDINGS.iter().map(|(id, _)| *id).collect()
}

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
    /// Apply the overrides `[tui]` carries over the fixed defaults.
    ///
    /// Only ids this client actually binds are read. A retired id such as
    /// `which-key.toggle` stays in the file, parses, and is ignored; an id set
    /// to `"none"` or `false` unbinds the default instead of falling back.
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkflowInput {
    #[default]
    None,
    /// The across-session run and definition list.
    List,
    /// The drill-down progress view.
    Progress,
    /// One agent's detail inside the progress view: arrows scroll it.
    Detail,
    /// The launch consent dialog.
    Approval,
    /// The save dialog.
    Save,
    /// The saved-approval list.
    Approvals,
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
    /// The top overlay takes `←` `→`: `/inspect` and `/settings`.
    pub sideways: bool,
    /// A permission request owns the request zone.
    pub permission: bool,
    /// A form owns the request zone.
    pub form: bool,
    /// The request appeared moments ago or the operator is still typing: only
    /// escape and ctrl+c reach it, and draft-editing keys still edit the draft.
    pub guard: bool,
    /// The active session has a turn in flight.
    pub running: bool,
    /// The agent panel has keyboard focus, so escape leaves it and `x` and
    /// `X` stop agents.
    pub agents: bool,
    /// The active session was opened from a parent, so escape returns to it.
    pub child: bool,
    pub draft_empty: bool,
    /// The editor is in shell mode.
    pub shell: bool,
    /// The workflow surface that owns input.
    pub workflow: WorkflowInput,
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
    Quit,
    Interrupt,
    Background,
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
    OpenWorkflows,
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
    RequestAllowOnce,
    RequestAllowAlways,
    RequestReject,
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
    /// Move the progress view selection.
    WorkflowUp,
    WorkflowDown,
    WorkflowPageUp,
    WorkflowPageDown,
    /// Scroll the launch dialog or the agent detail by rows.
    WorkflowScroll(isize),
    WorkflowDrill,
    WorkflowBack,
    WorkflowClose,
    WorkflowPause,
    WorkflowStop,
    WorkflowRestart,
    WorkflowSave,
    WorkflowFilter,
    WorkflowApprovals,
    WorkflowRevoke,
    WorkflowApproveOnce,
    WorkflowApproveAlways,
    WorkflowApproveDeny,
    WorkflowToggleScope,
    WorkflowSubmitSave,
}

/// The prefix state of a chord.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyState {
    prefix: bool,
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
        if key.kind != KeyEventKind::Press {
            return None;
        }
        if self.prefix {
            self.prefix = false;
            if map.reasoning.completes(key) {
                return Some(Action::ToggleReasoning);
            }
            return None;
        }
        if map.reasoning.starts(key) {
            self.prefix = true;
            return None;
        }
        if !matches!(map.reasoning, Chord::Sequence(..)) && map.reasoning.completes(key) {
            return Some(Action::ToggleReasoning);
        }

        // 1. The completion popup owns every key while it is open.
        if context.popup {
            if context.slash_popup && key.code == KeyCode::Enter && key.modifiers.is_empty() {
                return Some(Action::Submit);
            }
            return popup_key(key);
        }
        // 2. A pending request owns the request zone; the draft is untouched.
        if context.guard && (context.permission || context.form) && !aborts(key) {
            return held_key(key, map, context);
        }
        if context.permission {
            return permission_key(key);
        }
        if context.form {
            return form_key(key);
        }
        // 3. A workflow surface owns its own keys: select, drill, scroll,
        // pause, stop, restart, save and back.
        if context.workflow != WorkflowInput::None {
            return workflow_key(key, map, context.workflow);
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
        self.prefix
    }

    /// Drop a pending prefix, for example when a resize interleaves.
    pub fn cancel(&mut self) {
        self.prefix = false;
    }
}

/// Clean bracketed-paste content. The terminator and every control byte are
/// stripped, so a paste can never submit, approve or launch anything.
pub fn paste_text(input: &str) -> String {
    prepare_paste(input)
}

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

fn permission_key(key: KeyEvent) -> Option<Action> {
    if aborts(key) {
        return Some(Action::RequestReject);
    }
    match key.code {
        KeyCode::Char('a' | '1') if plain(key) => Some(Action::RequestAllowOnce),
        KeyCode::Char('s' | '2') if plain(key) => Some(Action::RequestAllowAlways),
        KeyCode::Char('d' | '3') if plain(key) => Some(Action::RequestReject),
        KeyCode::Up => Some(Action::ScrollUp),
        KeyCode::Down => Some(Action::ScrollDown),
        KeyCode::PageUp => Some(Action::ScrollUp),
        KeyCode::PageDown => Some(Action::ScrollDown),
        _ => None,
    }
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

fn workflow_key(key: KeyEvent, map: &KeyMap, input: WorkflowInput) -> Option<Action> {
    if key.code == KeyCode::Esc {
        return Some(Action::WorkflowBack);
    }
    match input {
        WorkflowInput::None => None,
        WorkflowInput::Approval => match key.code {
            KeyCode::Char('o') if plain(key) => Some(Action::WorkflowApproveOnce),
            KeyCode::Char('a') if plain(key) => Some(Action::WorkflowApproveAlways),
            KeyCode::Char('d') if plain(key) => Some(Action::WorkflowApproveDeny),
            _ => scroll_key(key),
        },
        WorkflowInput::Save => match key.code {
            KeyCode::Enter => Some(Action::WorkflowSubmitSave),
            KeyCode::Tab => Some(Action::WorkflowToggleScope),
            KeyCode::Backspace => Some(Action::DeleteBackward),
            KeyCode::Char(value) if plain(key) => Some(Action::Insert(value)),
            _ => None,
        },
        WorkflowInput::Approvals => match key.code {
            KeyCode::Up | KeyCode::Char('k') if plain(key) => Some(Action::Up),
            KeyCode::Down | KeyCode::Char('j') if plain(key) => Some(Action::Down),
            KeyCode::Char('x') | KeyCode::Char('d') if plain(key) => Some(Action::WorkflowRevoke),
            _ => None,
        },
        // The list takes typed text as its filter, so a plain letter never
        // acts on a run. Stop is deliberate: open the run, then stop it in the
        // progress view. A binding rebound to a modified chord still works.
        WorkflowInput::List => {
            if !matches!(map.workflow_approvals, Chord::Plain(_))
                && map.workflow_approvals.completes(key)
            {
                return Some(Action::WorkflowApprovals);
            }
            match key.code {
                KeyCode::Enter => Some(Action::WorkflowDrill),
                KeyCode::Up => Some(Action::Up),
                KeyCode::Down => Some(Action::Down),
                KeyCode::PageUp => Some(Action::ScrollUp),
                KeyCode::PageDown => Some(Action::ScrollDown),
                KeyCode::Backspace => Some(Action::DeleteBackward),
                KeyCode::Char(value) if plain(key) => Some(Action::Insert(value)),
                _ => None,
            }
        }
        WorkflowInput::Progress | WorkflowInput::Detail => {
            if map.workflow_pause.completes(key) {
                return Some(Action::WorkflowPause);
            }
            if map.workflow_stop.completes(key) {
                return Some(Action::WorkflowStop);
            }
            if map.workflow_restart.completes(key) {
                return Some(Action::WorkflowRestart);
            }
            if map.workflow_save.completes(key) {
                return Some(Action::WorkflowSave);
            }
            if map.workflow_filter.completes(key) {
                return Some(Action::WorkflowFilter);
            }
            if map.workflow_approvals.completes(key) {
                return Some(Action::WorkflowApprovals);
            }
            let card = input == WorkflowInput::Detail;
            match key.code {
                KeyCode::Enter => Some(Action::WorkflowDrill),
                KeyCode::Right if !card => Some(Action::WorkflowDrill),
                KeyCode::Left => Some(Action::WorkflowBack),
                KeyCode::Char(' ') if plain(key) => Some(Action::WorkflowClose),
                KeyCode::Up => Some(Action::WorkflowUp),
                KeyCode::Down => Some(Action::WorkflowDown),
                KeyCode::Char('k') | KeyCode::Char('j') | KeyCode::PageUp | KeyCode::PageDown
                    if card =>
                {
                    scroll_key(key)
                }
                KeyCode::PageUp => Some(Action::WorkflowPageUp),
                KeyCode::PageDown => Some(Action::WorkflowPageDown),
                KeyCode::Char('k') if plain(key) => Some(Action::WorkflowUp),
                KeyCode::Char('j') if plain(key) => Some(Action::WorkflowDown),
                _ => None,
            }
        }
    }
}

/// Rows a scroll key moves a scrollable workflow surface by.
const SCROLL_PAGE: isize = 10;

fn scroll_key(key: KeyEvent) -> Option<Action> {
    match key.code {
        KeyCode::Up => Some(Action::WorkflowScroll(-1)),
        KeyCode::Down => Some(Action::WorkflowScroll(1)),
        KeyCode::Char('k') if plain(key) => Some(Action::WorkflowScroll(-1)),
        KeyCode::Char('j') if plain(key) => Some(Action::WorkflowScroll(1)),
        KeyCode::PageUp => Some(Action::WorkflowScroll(-SCROLL_PAGE)),
        KeyCode::PageDown => Some(Action::WorkflowScroll(SCROLL_PAGE)),
        _ => None,
    }
}

fn overlay_key(key: KeyEvent, sideways: bool) -> Option<Action> {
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
    let backs_out = (context.agents || context.child) && key.code == KeyCode::Esc;
    if context.running && !backs_out && map.interrupt.completes(key) {
        return Some(Action::Interrupt);
    }
    if key.code == KeyCode::Esc {
        if context.shell && context.draft_empty {
            return Some(Action::ToggleShell);
        }
        return Some(Action::Back);
    }
    if map.page_up.completes(key) {
        return Some(Action::TranscriptPageUp);
    }
    if map.page_down.completes(key) {
        return Some(Action::TranscriptPageDown);
    }
    if key.code == KeyCode::Enter {
        if key
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT)
        {
            return Some(Action::Newline);
        }
        if context.draft_empty {
            return Some(Action::OpenChild);
        }
        return Some(Action::Submit);
    }
    if is_ctrl(key, KeyCode::Char('j')) {
        return Some(Action::Newline);
    }
    if key.modifiers.contains(KeyModifiers::ALT) {
        return match key.code {
            KeyCode::Up => Some(Action::HistoryPrevious),
            KeyCode::Down => Some(Action::HistoryNext),
            _ => None,
        };
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        if key.modifiers == KeyModifiers::CONTROL
            && key.code == KeyCode::Char('a')
            && !context.draft_empty
        {
            return Some(Action::SelectAll);
        }
        return control_key(key, map);
    }
    if key.modifiers.contains(KeyModifiers::SHIFT) {
        return match key.code {
            KeyCode::Left => Some(Action::SelectLeft),
            KeyCode::Right => Some(Action::SelectRight),
            KeyCode::Up => Some(Action::SelectUp),
            KeyCode::Down => Some(Action::SelectDown),
            KeyCode::Home => Some(Action::SelectHome),
            KeyCode::End => Some(Action::SelectEnd),
            KeyCode::Char('?') => Some(Action::OpenHelp),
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
    if context.home_shown && key.code == KeyCode::Esc && key.modifiers.is_empty() {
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

fn control_key(key: KeyEvent, map: &KeyMap) -> Option<Action> {
    if map.background.completes(key) {
        return Some(Action::Background);
    }
    if map.reemit.completes(key) {
        return Some(Action::Reemit);
    }
    if map.agents.completes(key) {
        return Some(Action::OpenAgents);
    }
    if map.sessions.completes(key) {
        return Some(Action::OpenSessions);
    }
    if map.models.completes(key) {
        return Some(Action::OpenModels);
    }
    if map.palette.completes(key) {
        return Some(Action::OpenPalette);
    }
    if map.workflows.completes(key) {
        return Some(Action::OpenWorkflows);
    }
    if map.help.completes(key) {
        return Some(Action::OpenHelp);
    }
    if map.retry.completes(key) {
        return Some(Action::RetryRejected);
    }
    if map.expand.completes(key) {
        return Some(Action::ToggleExpand);
    }
    if is_ctrl(key, KeyCode::Char('u')) {
        return Some(Action::ClearDraft);
    }
    None
}

fn plain(key: KeyEvent) -> bool {
    !key.modifiers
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
        Chord::Ctrl(code) | Chord::Plain(code) => code,
        Chord::Sequence(code, _) => code,
        Chord::None => return Ok(None),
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
