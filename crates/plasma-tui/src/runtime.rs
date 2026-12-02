//! The event loop: input, the event stream, the reducer and the one draw pass.
//!
//! There is exactly one writer: the reducer. Tokio tasks live at the I/O edge
//! and send messages back. Tokio never mutates `AppState`.
//!
//! Fullscreen mode draws the whole retained transcript on the alternate
//! screen from cached wrapped rows and prints it to the main screen on quit.
//! Inline mode commits finished blocks to native scrollback: session switches
//! clear the viewport and re-emit the recent page once the message read
//! settles, and committed rows are never repainted, so the omission line and
//! the page it introduces are written exactly once.
//!
//! Stream messages only mark the screen dirty; a frame is drawn at once when
//! the last one is older than `DRAW_GAP`, else at the end of that gap, so a
//! burst of deltas costs one frame per gap and a lone message waits for none.

use crate::agents;
use crate::composer::{self, Popup};
use crate::keys::{Action, KeyContext, KeyMap, KeyState};
use crate::layout::{self, StatusInput};
use crate::logging::Logger;
use crate::overlays;
pub use crate::overlays::OverlayView;
pub use crate::screen::{
    FullscreenTail, Screen, composer_contents, dialog_contents, dialog_rows, fullscreen_tail,
    render_screen,
};
use crate::screen::{
    composer_contents_focused, dialog_chrome, dialog_height, fullscreen_tail_with_banner,
};
use crate::terminal::{self, TerminalSession};
use crate::theme::{ColorTier, TextRole, Theme};
use crate::transcript::{self, Fold, Renderer};
use crate::wiring::{self, LaunchArgs};
use plasma_protocol::{Client, EventClient, LocationQuery};
use plasma_tui_core::{
    AppState, BlockId, BlockKind, Effect, Msg, Overlay, ScreenMode, prepare_paste, surface_rows,
    update,
};
use ratatui::crossterm::event::{self, KeyEvent, KeyEventKind};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::collections::{BTreeSet, HashMap};
use std::io::IsTerminal;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// The tick that keeps elapsed timers moving while a turn is live. It also
/// bounds how often stream messages can redraw.
const TICK: Duration = Duration::from_millis(33);
/// Throttled live tick over SSH/mosh to avoid saturating remote links.
const REMOTE_TICK: Duration = Duration::from_millis(100);
/// The least time between a frame and the next one a stream message asks for.
const DRAW_GAP: Duration = Duration::from_millis(16);
/// The tick while nothing moves on screen. It only advances the clock and
/// notices a stop signal, well inside the signal thread's grace period.
const IDLE_TICK: Duration = Duration::from_millis(250);
/// The frame cadence (~15 FPS) for the morphing plasma orb on the welcome intro.
const WELCOME_TICK: Duration = Duration::from_millis(66);
/// Throttled orb animation cadence (~4 FPS) over SSH/mosh.
const REMOTE_WELCOME_TICK: Duration = Duration::from_millis(250);
/// How long the composer cursor stays shown, then hidden, while idle.
const BLINK: Duration = Duration::from_millis(530);
/// Maximum length of an overlay filter string after a bracketed paste.
const MAX_OVERLAY_FILTER_CHARS: usize = 256;
/// How long after a request appears, or after the last typed-ahead key, the
/// keys that would answer it are held back.
const REQUEST_GUARD: Duration = Duration::from_millis(500);
/// How often host CPU, RAM, and disk space refresh while the terminal is focused.
const STATS_POLL: Duration = Duration::from_secs(5);
/// Maximum additional queued events drained after the initial event in one
/// `Runtime::run` iteration (64 events total per batch).
const MAX_COALESCE_EXTRA: usize = 63;

/// Pop one queued item from `rx` while `remaining > 0`, decrementing
/// `remaining` on success so a loop iteration processes at most a bounded batch.
fn take_queued<T>(rx: &mut UnboundedReceiver<T>, remaining: &mut usize) -> Option<T> {
    if *remaining == 0 {
        return None;
    }
    let item = rx.try_recv().ok()?;
    *remaining -= 1;
    Some(item)
}

fn is_interactive_input(input: &Input) -> bool {
    !matches!(input, Input::Resize)
}

/// True for explicit operator interaction (key, paste) that proves the terminal
/// window is active even if a prior `FocusIn` event was dropped by tmux, SSH,
/// or a mobile terminal.
fn is_user_action(input: &Input) -> bool {
    matches!(input, Input::Key(_) | Input::Paste(_))
}

/// Who owns the next key press, from the state and the runtime's own view.
pub fn key_context(state: &AppState, popup: bool) -> KeyContext {
    let active = state.active_session();
    let scope = state.request_scope();
    let form = state.requests.form_in(&scope).is_some();
    // An overlay can cover the request zone, so it keeps the keys: a filter
    // typed there must never answer a request the operator cannot see. The
    // request owns the keys again once it is closed.
    let overlay = !state.overlays.is_empty();
    KeyContext {
        // A request drawn in the draft's place owns the keys; the popup of the
        // hidden draft waits until it is answered.
        popup: popup && !form,
        slash_popup: false,
        overlay,
        sideways: state.overlays.top() == Some(Overlay::Settings),
        form: form && !overlay,
        guard: false,
        running: active.is_some_and(|session_id| state.sessions.is_running(session_id)),
        agents: false,
        draft_empty: state.composer.draft().is_empty(),
        shell: state.composer.mode() == plasma_tui_core::Mode::Shell,
        stop_ask: state.stop_ask.is_some(),
        home: !overlay && state.home_navigates(),
        home_selected: state.home_selected().is_some(),
        home_shown: state.home_visible()
            && state.composer.draft().is_empty()
            && state.composer.mode() != plasma_tui_core::Mode::Shell,
    }
}

/// The request that owns the keys: the head form of the active scope, and none
/// while an overlay covers the request zone.
pub fn request_head(state: &AppState) -> Option<String> {
    if state.requests.forms().is_empty() {
        return None;
    }
    if !state.overlays.is_empty() {
        return None;
    }
    let scope = state.request_scope();
    state.requests.form_in(&scope).map(|form| form.id.clone())
}

/// Keeps keys typed ahead of a request from answering it. A key typed
/// within [`REQUEST_GUARD`] of the request appearing is held back, and each
/// held key restarts the wait, so a burst of typing stays held until the
/// operator pauses. The first key after a pause answers.
#[derive(Debug, Clone, Default)]
pub struct RequestGuard {
    head: Option<String>,
    until: Option<Instant>,
}

impl RequestGuard {
    /// Record the request that owns the keys at `now`; a new one arms the guard.
    pub fn watch(&mut self, head: Option<String>, now: Instant) {
        if head == self.head {
            return;
        }
        self.until = head.as_ref().map(|_| now + REQUEST_GUARD);
        self.head = head;
    }

    /// Whether a key pressed at `now` is held back.
    pub fn holds(&mut self, now: Instant) -> bool {
        let Some(until) = self.until else {
            return false;
        };
        if now >= until {
            self.until = None;
            return false;
        }
        self.until = Some(now + REQUEST_GUARD);
        true
    }
}

/// One input event from the terminal thread.
#[derive(Debug, Clone)]
enum Input {
    Key(KeyEvent),
    Paste(String),
    Resize,
    Focus(bool),
}

/// The page a switch or a re-emit writes to scrollback.
#[derive(Debug, Clone, Default)]
pub struct HistoryEmission {
    pub rows: Vec<Line<'static>>,
    pub ids: Vec<BlockId>,
    pub runs: Vec<(BlockId, usize)>,
}

/// Render every retained block for the active session. `ctrl+l` uses this so a
/// deliberate re-emit keeps the whole retained window at the new width.
pub fn reemit(
    renderer: &mut Renderer,
    state: &AppState,
    now: f64,
    width: u16,
) -> Option<HistoryEmission> {
    state.active_session()?;
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let mut output = HistoryEmission::default();
    for item in transcript::sequence(&blocks, &subagents)
        .into_iter()
        .take_while(|item| item.complete())
    {
        if let transcript::Item::Block(block) | transcript::Item::Spawner(block, _) = &item
            && let BlockKind::ToolRun(run) = &block.kind
        {
            output.runs.push((block.id.clone(), run.calls.len()));
        }
        output.ids.push(item.id().clone());
        output.rows.extend(renderer.render_item(item, now, width));
        output.rows.push(Line::default());
    }
    Some(output)
}

/// Render every completed block for one session, with one blank row between
/// blocks. `None` when there is no session.
pub fn emission(
    renderer: &mut Renderer,
    state: &AppState,
    now: f64,
    width: u16,
) -> Option<HistoryEmission> {
    if !state.can_emit() {
        return None;
    }
    reemit(renderer, state, now, width)
}

/// The sessions a child was opened from, innermost last, for breadcrumbs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trail {
    parents: Vec<String>,
}

impl Trail {
    /// Record `current` before opening `child`. Opening the shown session again
    /// adds nothing; navigating to a session already in the trail unwinds back
    /// to that entry instead of accumulating duplicates.
    pub fn enter(&mut self, current: Option<&str>, child: &str) {
        if current == Some(child) {
            return;
        }
        if let Some(pos) = self.parents.iter().position(|id| id == child) {
            self.parents.truncate(pos);
            return;
        }
        if let Some(current) = current {
            if let Some(pos) = self.parents.iter().position(|id| id == current) {
                self.parents.truncate(pos + 1);
            } else {
                self.parents.push(current.to_string());
            }
        }
    }

    /// Rebuild the breadcrumb trail from `session_id`'s parent chain (empty for
    /// a root session), used when jumping directly via `/sessions`.
    pub fn for_session(state: &AppState, session_id: &str) -> Self {
        let mut parents = Vec::new();
        let mut seen = BTreeSet::from([session_id.to_owned()]);
        let mut cur = session_id;
        while let Some(parent) = state.task_parent(cur) {
            if !seen.insert(parent.to_owned()) {
                break;
            }
            parents.push(parent.to_owned());
            cur = parent;
        }
        parents.reverse();
        Self { parents }
    }

    /// Pop the most recent parent from the trail.
    pub fn back(&mut self) -> Option<String> {
        self.parents.pop()
    }

    pub fn parents(&self) -> &[String] {
        &self.parents
    }

    pub fn is_empty(&self) -> bool {
        self.parents.is_empty()
    }
}

/// The single atomic effect of `Action::Back`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BackOutcome {
    DismissedPopup,
    LeftAgents,
    PopOverlay,
    LeaveChild(String),
    Nothing,
}

/// Inline display state that is not part of the core model.
#[derive(Debug, Clone, Default)]
struct View {
    popup: Option<Popup>,
    /// Escape closed the popup; editing opens it again.
    popup_dismissed: bool,
    /// The sessions a child was opened from, for breadcrumbs.
    trail: Trail,
    /// The `@` query the last file lookup was sent for.
    file_query: Option<String>,
    /// The agent identity the arrows moved to, even if the row has disappeared.
    agent_focus: Option<AgentFocus>,
    /// Composer revision when `agent_focus` was set, so any edit drops focus.
    agent_focus_rev: u64,
    /// Stateful top row index of the agents panel window while navigating.
    agent_scroll: usize,
    /// Timestamp of the last `Action::Interrupt` so a double-Esc while
    /// interrupting a running child does not immediately leave the child.
    last_interrupt: Option<Instant>,
}

#[derive(Debug, Clone)]
enum AgentFocus {
    Session(String),
    Task(String),
}

impl View {
    fn key_context(&self, state: &AppState) -> KeyContext {
        let mut context = key_context(state, self.popup.is_some());
        context.slash_popup = context.popup
            && self
                .popup
                .as_ref()
                .is_some_and(|popup| popup.kind != composer::PopupKind::Mention);
        context.agents = self
            .active_agent_index(state, &agents::panel(state))
            .is_some();
        context
    }

    fn agent_focus_active(&self, state: &AppState) -> bool {
        self.agent_focus.is_some() && self.agent_focus_rev == state.composer.revision()
    }

    fn clear_agent_focus(&mut self) {
        self.agent_focus = None;
    }

    fn focus_agent(&mut self, panel: &agents::AgentPanel, idx: Option<usize>, revision: u64) {
        self.agent_focus = idx.and_then(|idx| {
            let row = panel.agents.get(idx)?;
            if let Some(id) = &row.session_id {
                Some(AgentFocus::Session(id.clone()))
            } else {
                row.task_id.clone().map(AgentFocus::Task)
            }
        });
        self.agent_focus_rev = revision;
        if let Some(idx) = idx.filter(|idx| *idx < panel.agents.len()) {
            self.agent_scroll = agents::window(panel, Some(idx), Some(self.agent_scroll)).start;
        }
    }

    fn agent_index(&self, panel: &agents::AgentPanel) -> Option<usize> {
        let focus = self.agent_focus.as_ref()?;
        panel.agents.iter().position(|row| match focus {
            AgentFocus::Session(id) => row.session_id.as_ref() == Some(id),
            AgentFocus::Task(id) => row.task_id.as_ref() == Some(id),
        })
    }

    fn active_agent_index(&self, state: &AppState, panel: &agents::AgentPanel) -> Option<usize> {
        self.agent_focus_active(state)
            .then(|| self.agent_index(panel))
            .flatten()
    }

    fn move_agent(&mut self, state: &AppState, delta: isize) {
        let panel = agents::panel(state);
        let focus = match self.active_agent_index(state, &panel) {
            Some(0) if delta < 0 => None,
            Some(idx) => Some(idx.saturating_add_signed(delta).min(panel.agents.len() - 1)),
            None if delta > 0 => initial_agent_focus(&panel),
            None => None,
        };
        self.focus_agent(&panel, focus, state.composer.revision());
    }

    fn step_down_into_agents(&mut self, state: &AppState) -> bool {
        let panel = agents::panel(state);
        if !down_reaches_agents(state, &panel) {
            return false;
        }
        self.focus_agent(
            &panel,
            initial_agent_focus(&panel),
            state.composer.revision(),
        );
        true
    }

    /// Perform at most one atomic back step: dismiss popup, leave agents panel,
    /// pop top overlay, or (when idle and not right after an interrupt) return
    /// from a child session to its parent.
    fn back(&mut self, state: &AppState) -> BackOutcome {
        if self.popup.take().is_some() {
            self.popup_dismissed = true;
            return BackOutcome::DismissedPopup;
        }
        let panel = agents::panel(state);
        if self.active_agent_index(state, &panel).is_some() {
            self.clear_agent_focus();
            return BackOutcome::LeftAgents;
        }
        self.clear_agent_focus();
        if !state.overlays.is_empty() {
            return BackOutcome::PopOverlay;
        }
        let cooled = self
            .last_interrupt
            .is_none_or(|at| at.elapsed() >= Duration::from_millis(400));
        if cooled {
            if let Some(parent) = self.trail.back() {
                return BackOutcome::LeaveChild(parent);
            }
            if let Some(parent) = state
                .active_session()
                .and_then(|active| state.task_parent(active))
            {
                return BackOutcome::LeaveChild(parent.to_owned());
            }
        }
        BackOutcome::Nothing
    }

    fn focused_agent_session<'a>(&self, panel: &'a agents::AgentPanel) -> Option<&'a str> {
        panel
            .agents
            .get(self.agent_index(panel)?)?
            .session_id
            .as_deref()
    }

    /// Outer `Some` owns the action, even when there is no session to open.
    fn agent_open_target(&self, state: &AppState, action: &Action) -> Option<Option<String>> {
        match action {
            Action::OpenChild => Some(if self.agent_focus_active(state) {
                self.focused_agent_session(&agents::panel(state))
                    .map(str::to_owned)
            } else {
                transcript::active_child(state)
            }),
            Action::OverlayAccept => {
                let surface = state.overlays.top_surface()?;
                if surface.kind() != Overlay::Agents {
                    return None;
                }
                Some(
                    surface_rows(state, surface)
                        .items()
                        .get(surface.selected())
                        .map(|row| row.id.clone()),
                )
            }
            _ => None,
        }
    }
}

fn update_preserving_agent_selection(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    let rows_may_change = match &msg {
        Msg::Event(event) => {
            event.event_type == "task.updated" || event.event_type.starts_with("session.")
        }
        Msg::SessionLoaded(_) | Msg::SessionsLoaded(_) | Msg::TasksLoaded { .. } => true,
        _ => false,
    };
    if !rows_may_change {
        return update(state, msg);
    }
    let selected = state.overlays.surface(Overlay::Agents).and_then(|surface| {
        let rows = surface_rows(state, surface);
        let row = rows.items().get(surface.selected())?;
        Some((state.active_session()?.to_owned(), row.id.clone()))
    });
    let effects = update(state, msg);
    if let Some((parent, id)) = selected
        && state.active_session() == Some(parent.as_str())
        && let Some(surface) = state.overlays.surface(Overlay::Agents)
    {
        let rows = surface_rows(state, surface);
        if let Some(idx) = rows.items().iter().position(|row| row.id == id) {
            let delta = idx as isize - surface.selected().min(rows.items().len() - 1) as isize;
            if let Some(surface) = state.overlays.surface_mut(Overlay::Agents) {
                surface.move_selection(delta, rows.items().len());
            }
        } else if let Some(surface) = state.overlays.surface_mut(Overlay::Agents) {
            // Keep the picker owning Enter, but don't select the row now at that index.
            surface.clear_selection();
        }
    }
    effects
}

/// The running client.
pub(crate) struct Runtime {
    state: AppState,
    renderer: Renderer,
    terminal: TerminalSession,
    theme: Theme,
    client: Arc<Client>,
    location: Option<LocationQuery>,
    inbox: UnboundedReceiver<Msg>,
    inputs: UnboundedReceiver<Input>,
    input_stop: Arc<std::sync::atomic::AtomicBool>,
    input_thread: Option<std::thread::JoinHandle<()>>,
    effect_tx: UnboundedSender<Msg>,
    /// Mutating effects run one at a time, in the order the reducer emitted
    /// them, so two prompts reach the kernel inbox in submission order.
    ordered_tx: UnboundedSender<(Effect, Option<LocationQuery>)>,
    /// Coalesced reads in flight; true when another was asked for meanwhile.
    inflight: Arc<Mutex<HashMap<String, bool>>>,
    effects: Vec<Effect>,
    stats_task: Option<tokio::task::JoinHandle<()>>,
    stats_directory: Option<String>,
    stats_polled: Option<Instant>,
    stats_sampler: Arc<tokio::sync::Mutex<crate::system_stats::Sampler>>,
    keymap: KeyMap,
    keys: KeyState,
    guard: RequestGuard,
    guard_held: bool,
    view: View,
    mode: ScreenMode,
    remote: bool,
    /// Transcript rows the last fullscreen frame showed, for paging.
    page_rows: usize,
    quit: bool,
    dirty: bool,
    drawn: tokio::time::Instant,
    focused: bool,
    /// Whether the blinking cursor is in its shown phase, and since when.
    caret: (bool, tokio::time::Instant),
    attention: bool,
    /// The transcript rows and width of the last draw, so a row growth at the
    /// same width says new output arrived.
    tail_rows: (u16, usize),
    /// The session whose recent page was already written.
    emitted: Option<String>,
    /// Whether the top orb banner has been committed into inline scrollback
    /// since launch or the last screen/session reset.
    banner_committed: bool,
    /// Whether the live morphing Plasma orb header was on screen in the last frame.
    banner_visible: bool,
    /// Rewrite every retained block on the next draw (`ctrl+l`).
    reemit_all: bool,
    history_view: bool,
    /// Active live output stream viewer for an anchored background shell command.
    shell_view: Option<crate::shell_view::ShellView>,
    /// The width of the last draw, used for request-zone scrolling.
    last_width: u16,
    /// The height of the last draw, used to seed inline history paging.
    last_height: u16,
    /// `terminal.title` from `[tui]`.
    terminal_title: bool,
    /// `session.thinking` from `[tui]`, applied to a session the first time
    /// it is shown unless the operator toggled it in this process.
    reasoning_default: bool,
    reasoning_touched: BTreeSet<String>,
    log: Logger,
    started_at: Option<Instant>,
}

impl Runtime {
    pub(crate) async fn start(
        client: Client,
        events: &mut EventClient,
        args: LaunchArgs,
    ) -> Result<Self, String> {
        let started_at = Instant::now();
        terminal::require_capable(&terminal::environment)?;
        terminal::attach_terminal()?;
        let loaded = crate::config::load();
        let log = Logger::init();
        if let Some(warning) = &loaded.warning {
            eprintln!("plasma-tui: {warning}; using defaults");
            log.event(&format!("config warning: {warning}"));
        }
        let config = loaded.config;
        let theme = Theme::detect(terminal::environment);
        let keymap = KeyMap::from_config(&config).map_err(|error| error.to_string())?;
        let settings = crate::state::load_preferences().settings;
        events
            .subscribe()
            .await
            .map_err(|error| format!("could not subscribe to events: {error}"))?;
        let session_id = match wiring::initial_session(&client, &args).await {
            Ok(session_id) => session_id,
            Err(error) => {
                log.event(&format!("could not find a session to continue: {error}"));
                None
            }
        };
        let mode = args
            .screen
            .as_deref()
            .and_then(ScreenMode::parse)
            .or(settings.screen_mode())
            .or(config.terminal.screen)
            .unwrap_or_default();
        let theme = themed(theme, &settings);
        ratatui::crossterm::style::force_color_output(theme.color_tier() != ColorTier::Mono);
        let terminal = TerminalSession::start_with_config(
            config.terminal.kitty_keyboard,
            config.terminal.title.unwrap_or(false),
            mode,
        )
        .map_err(|error| format!("could not start the terminal: {error}"))?;
        // The terminal's hook restores first; this one writes the report and
        // prints the final line naming the log file.
        crate::logging::install_panic_hook(log.clone());
        log.event(&format!(
            "start plasma {} built={} pid={} session={}",
            wiring::VERSION,
            std::env::current_exe()
                .and_then(std::fs::metadata)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |elapsed| elapsed.as_secs()),
            std::process::id(),
            session_id.as_deref().unwrap_or("-")
        ));

        let (inbox_tx, inbox) = tokio::sync::mpsc::unbounded_channel();
        let (input_tx, inputs) = tokio::sync::mpsc::unbounded_channel();
        let input_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let input_thread = Some(spawn_input(input_tx, Arc::clone(&input_stop)));
        let client = Arc::new(client);
        let ordered_tx = spawn_ordered(Arc::clone(&client), inbox_tx.clone());
        let mut state = AppState::default();
        state.composer.set_process(wiring::process_tag());
        state.keybinds = keymap.labels();
        state.screen = mode;
        let reasoning_default = settings
            .thinking
            .or(config.session.thinking)
            .unwrap_or(true);
        update(&mut state, Msg::SettingsLoaded(settings));
        if let Some(session_id) = session_id {
            update(&mut state, Msg::SelectSession { session_id });
        }
        if let Some(session_id) = state.active_session().map(str::to_string) {
            state
                .overlays
                .set_reasoning_visible(&session_id, reasoning_default);
        }
        let effects = vec![Effect::FetchLocation, Effect::FetchConfig];
        let renderer = Renderer::new(theme);
        let remote = terminal::is_remote();
        Ok(Self {
            state,
            renderer,
            terminal,
            theme,
            client,
            location: args.directory.map(LocationQuery::directory),
            inbox,
            inputs,
            input_stop,
            input_thread,
            ordered_tx,
            effect_tx: inbox_tx,
            inflight: Arc::default(),
            effects,
            stats_task: None,
            stats_directory: None,
            stats_polled: None,
            stats_sampler: Arc::new(tokio::sync::Mutex::new(crate::system_stats::Sampler::new())),
            keymap,
            keys: KeyState::default(),
            guard: RequestGuard::default(),
            guard_held: false,
            view: View::default(),
            mode,
            remote,
            page_rows: 0,
            quit: false,
            dirty: true,
            drawn: tokio::time::Instant::now(),
            focused: true,
            caret: (true, tokio::time::Instant::now()),
            attention: false,
            tail_rows: (0, 0),
            emitted: None,
            banner_committed: false,
            banner_visible: true,
            reemit_all: false,
            history_view: false,
            shell_view: None,
            last_width: 80,
            last_height: 24,
            terminal_title: config.terminal.title.unwrap_or(false),
            reasoning_default,
            reasoning_touched: BTreeSet::new(),
            log,
            started_at: Some(started_at),
        })
    }

    /// Run until the operator quits or the local event stream closes.
    pub(crate) async fn run(mut self, mut events: EventClient) -> Result<(), String> {
        terminal::record_tmux_session(self.state.active_session());
        let welcome_step = welcome_tick_for(self.remote);
        let mut next_tick = tokio::time::Instant::now() + tick_period_for(true, self.remote);
        let mut next_welcome = tokio::time::Instant::now() + welcome_step;
        let mut was_animating = false;
        self.spawn_effects();
        let result = loop {
            // A stream message only marks the screen dirty; the next input or
            // tick draws it, so a burst of deltas costs one frame.
            // Suppress WELCOME_TICK when the main live tick is already active.
            let animate_welcome = self.focused
                && self.banner_visible
                && crate::home::welcome_visible(&self.state)
                && !self.history_view
                && self.shell_view.is_none()
                && !tick_redraws(&self.state);
            if animate_welcome && !was_animating {
                next_welcome = tokio::time::Instant::now() + welcome_step;
            }
            was_animating = animate_welcome;
            let blink_active = self.focused
                && !self.history_view
                && self.shell_view.is_none()
                && self.state.overlays.is_empty()
                && self.form_id().is_none()
                && !self.view.agent_focus_active(&self.state);
            let (frame, ticked) = tokio::select! {
                biased;
                input = self.inputs.recv() => {
                    let Some(input) = input else {
                        break Ok(());
                    };
                    let was_dirty = self.dirty;
                    let mut interacted = is_interactive_input(&input);
                    let mut user_acted = is_user_action(&input);
                    let mut resized = matches!(input, Input::Resize);
                    self.on_input(input);
                    let mut remaining = MAX_COALESCE_EXTRA;
                    while !self.quit {
                        let Some(next) = take_queued(&mut self.inputs, &mut remaining) else {
                            break;
                        };
                        interacted |= is_interactive_input(&next);
                        user_acted |= is_user_action(&next);
                        resized |= matches!(next, Input::Resize);
                        self.on_input(next);
                    }
                    self.watch_request();
                    if user_acted && !self.focused {
                        self.focused = true;
                        self.write_title(false);
                        self.dirty = true;
                    }
                    if interacted {
                        if !self.caret.0 {
                            self.dirty = true;
                        }
                        self.caret = (true, tokio::time::Instant::now());
                    }
                    let frame = interacted
                        || (!was_dirty && self.dirty && !resized)
                        || draw_wait(self.drawn.elapsed()).is_zero();
                    (frame, None)
                }
                Some(msg) = self.inbox.recv() => {
                    self.on_message(msg);
                    let mut remaining = MAX_COALESCE_EXTRA;
                    while !self.quit {
                        let Some(next) = take_queued(&mut self.inbox, &mut remaining) else {
                            break;
                        };
                        self.on_message(next);
                    }
                    self.watch_request();
                    (draw_wait(self.drawn.elapsed()).is_zero(), None)
                }
                event = events.next() => {
                    match event {
                        Ok(event) => self.on_message(Msg::Event(Box::new(event))),
                        Err(error) => break Err(format!("could not read events: {error}")),
                    }
                    self.watch_request();
                    (draw_wait(self.drawn.elapsed()).is_zero(), None)
                }
                () = tokio::time::sleep_until(next_tick) => (true, Some(self.on_tick())),
                () = tokio::time::sleep_until(next_welcome), if animate_welcome => {
                    self.dirty = true;
                    next_welcome = tokio::time::Instant::now() + welcome_step;
                    (true, None)
                }
                () = tokio::time::sleep_until(self.caret.1 + BLINK), if blink_active => {
                    self.caret = (!self.caret.0, tokio::time::Instant::now());
                    self.dirty = true;
                    (true, None)
                }
            };
            // The fast tick runs only while a clock moves on screen or a
            // message left the screen dirty; an idle client wakes four times
            // a second instead of thirty.
            let now = tokio::time::Instant::now();
            if let Some(redraws) = ticked {
                next_tick = now + tick_period_for(redraws, self.remote);
            } else if self.dirty && !frame {
                next_tick = next_tick.min(now + draw_wait(now.duration_since(self.drawn)));
            }
            self.spawn_effects();
            if frame && (self.dirty || ticked.is_some()) {
                let size = match self.terminal.read_size() {
                    Ok(size) => size,
                    Err(error) => break Err(format!("could not read terminal size: {error}")),
                };
                if self.dirty || self.terminal.size_changed(size) {
                    if let Err(error) = self.draw(size) {
                        break Err(format!("render failed: {error}"));
                    }
                    self.dirty = false;
                    self.drawn = tokio::time::Instant::now();
                    if let Some(at) = self.started_at.take() {
                        self.log.event(&format!(
                            "interactive {}ms after launch",
                            at.elapsed().as_millis()
                        ));
                        crate::highlight::warm_async();
                    }
                }
            }
            if self.quit {
                break Ok(());
            }
        };
        update(&mut self.state, Msg::Shutdown);
        if let Some(task) = self.stats_task.take() {
            task.abort();
        }
        // Stop the stdin reader thread before restoring terminal mode so
        // disable_raw_mode never races with event::poll/read.
        self.input_stop
            .store(true, std::sync::atomic::Ordering::Release);
        self.inputs.close();
        if let Some(handle) = self.input_thread.take() {
            let _ = handle.join();
        }
        self.terminal.restore();
        if result.is_ok()
            && !terminal::stop_requested()
            && let Some(session_id) = self.resumable_session()
        {
            let color = std::io::stdout().is_terminal()
                && self.theme.color_tier() != ColorTier::Mono
                && (std::env::var("TERM").is_ok_and(|t| t != "dumb")
                    || std::env::var("WT_SESSION").is_ok_and(|v| !v.trim().is_empty()));
            println!("{}", wiring::resume_line(&session_id, color));
        }
        result
    }

    /// The top-level session the operator was in, once it holds a message:
    /// a child session resumes through its parent.
    fn resumable_session(&self) -> Option<String> {
        let mut id = self.state.active_session()?.to_string();
        while let Some(parent) = self
            .state
            .sessions
            .get(&id)
            .and_then(|summary| summary.parent_id.clone())
        {
            id = parent;
        }
        (!self.state.transcript.messages(&id).is_empty()).then_some(id)
    }

    fn on_input(&mut self, input: Input) {
        if matches!(input, Input::Key(_) | Input::Paste(_)) && !self.focused {
            self.focused = true;
            self.write_title(false);
            self.dirty = true;
        }
        match input {
            Input::Key(key) => {
                self.guard_held =
                    key.kind == KeyEventKind::Press && self.guard.holds(Instant::now());
                let context = if self.shell_view.is_some() {
                    KeyContext {
                        stop_ask: self.state.stop_ask.is_some(),
                        ..KeyContext::idle()
                    }
                } else if self.history_view {
                    KeyContext::idle()
                } else {
                    self.context()
                };
                let action = self.keys.dispatch(key, &self.keymap, &context);
                if let Some(action) = action {
                    self.apply(action);
                }
            }
            Input::Paste(text) => {
                if !self.guard.holds(Instant::now()) {
                    self.paste(&text);
                }
            }
            Input::Resize => {
                self.keys.cancel();
                self.page_rows = 0;
                self.dirty = true;
            }
            Input::Focus(focused) => {
                self.focused = focused;
                if focused {
                    self.write_title(false);
                    self.poll_system_stats();
                }
                self.dirty = true;
            }
        }
    }

    fn context(&self) -> KeyContext {
        KeyContext {
            guard: self.guard_held,
            ..self.view.key_context(&self.state)
        }
    }

    fn watch_request(&mut self) {
        self.guard.watch(request_head(&self.state), Instant::now());
    }

    fn paste(&mut self, text: &str) {
        if self.history_view || self.shell_view.is_some() {
            return;
        }
        let text = prepare_paste(text);
        if text.is_empty() {
            return;
        }
        let context = self.context();
        if context.form {
            if let Some(form) = self.form_id() {
                for value in text.chars().filter(|value| *value != '\n') {
                    self.state.requests.insert_form(&form, value);
                }
                self.dirty = true;
            }
            return;
        }
        if context.overlay {
            if let Some(msg) = paste_into_overlay(&mut self.state, &text) {
                self.send(msg);
            } else if self.state.overlays.top() == Some(Overlay::Form) {
                self.dirty = true;
            }
            return;
        }
        self.view.agent_focus = None;
        self.state.home_sel = None;
        self.state.home_on = false;
        self.state.home_return = None;
        self.state.home_return_rev = None;
        self.state.composer.paste(&text);
        self.view.popup_dismissed = false;
        self.refresh_popup();
        self.dirty = true;
    }

    fn apply(&mut self, action: Action) {
        if self.shell_view.is_some() {
            match action {
                Action::StopAnswer(yes) => self.send(Msg::AnswerStop { yes }),
                Action::Back => {
                    self.shell_view = None;
                    self.dirty = true;
                }
                Action::Up | Action::HistoryPrevious => {
                    if let Some(view) = &mut self.shell_view {
                        view.scroll.scroll(-1);
                        self.dirty = true;
                    }
                }
                Action::Down | Action::HistoryNext => {
                    if let Some(view) = &mut self.shell_view {
                        view.scroll.scroll(1);
                        self.dirty = true;
                    }
                }
                Action::TranscriptPageUp => {
                    let delta = -page(self.page_rows);
                    if let Some(view) = &mut self.shell_view {
                        view.scroll.scroll(delta);
                        self.dirty = true;
                    }
                }
                Action::TranscriptPageDown => {
                    let delta = page(self.page_rows);
                    if let Some(view) = &mut self.shell_view {
                        view.scroll.scroll(delta);
                        self.dirty = true;
                    }
                }
                Action::Home => {
                    if let Some(view) = &mut self.shell_view {
                        view.scroll.jump_to(0);
                        self.dirty = true;
                    }
                }
                Action::End => {
                    if let Some(view) = &mut self.shell_view {
                        view.scroll.follow();
                        self.dirty = true;
                    }
                }
                Action::Insert('x') => {
                    let stop = self.shell_view.as_ref().and_then(|v| {
                        let task = self.state.tasks.task(&v.task_id)?;
                        crate::shell_view::stoppable(Some(task))
                            .then(|| (v.task_id.clone(), format!("$ {}", task.title)))
                    });
                    if let Some((task_id, label)) = stop {
                        self.send(Msg::AskStop {
                            tasks: vec![task_id],
                            label,
                        });
                    }
                }
                Action::ClearDraft => {
                    let stop = self.shell_view.as_ref().and_then(|v| {
                        let task = self.state.tasks.task(&v.task_id)?;
                        crate::shell_view::stoppable(Some(task))
                            .then(|| (v.task_id.clone(), format!("$ {}", task.title)))
                    });
                    if let Some((task_id, label)) = stop {
                        self.send(Msg::AskStop {
                            tasks: vec![task_id],
                            label,
                        });
                    } else {
                        self.shell_view = None;
                        self.dirty = true;
                    }
                }
                _ => {}
            }
            return;
        }
        if self.history_view {
            match action {
                Action::Back => {
                    self.history_view = false;
                    self.send(Msg::FollowTranscript);
                }
                Action::Up => self.scroll_transcript(-1),
                Action::Down => self.scroll_transcript(1),
                Action::Home => self.scroll_transcript(isize::MIN / 2),
                Action::End => self.scroll_transcript(isize::MAX / 2),
                Action::TranscriptPageUp => self.scroll_transcript(-page(self.page_rows)),
                Action::TranscriptPageDown => self.scroll_transcript(page(self.page_rows)),
                Action::ToggleReasoning => self.send(Msg::ToggleReasoning),
                _ => {}
            }
            return;
        }
        match action {
            Action::Interrupt => {
                self.view.last_interrupt = Some(Instant::now());
                self.send(Msg::Interrupt);
            }
            Action::ClearDraft => {
                if !self.state.composer.draft().is_empty()
                    || self.state.composer.mode() == plasma_tui_core::Mode::Shell
                {
                    self.state.composer.clear_draft();
                    self.view.clear_agent_focus();
                }
                self.view.popup = None;
                self.view.popup_dismissed = false;
                self.dirty = true;
            }
            Action::Submit => {
                if let Some(popup) = self.view.popup.take() {
                    composer::complete_for_submit(&mut self.state, &popup);
                }
                self.view.popup_dismissed = false;
                self.send(Msg::SubmitPrompt);
            }
            Action::Newline => self.edit(|editor| editor.insert_newline()),
            Action::ToggleReasoning => self.send(Msg::ToggleReasoning),
            Action::TranscriptPageUp => {
                let rows = self.effective_page_rows();
                self.scroll_transcript(-page(rows));
            }
            Action::TranscriptPageDown => {
                let rows = self.effective_page_rows();
                self.scroll_transcript(page(rows));
            }
            Action::Reemit => {
                let _ = self.terminal.clear_scrollback();
                self.renderer.reset();
                self.emitted = None;
                self.banner_committed = false;
                self.banner_visible = true;
                self.reemit_all = true;
                self.dirty = true;
            }
            Action::RetryRejected => {
                let rejection =
                    self.state
                        .blocks()
                        .into_iter()
                        .rev()
                        .find_map(|block| match &block.kind {
                            BlockKind::Rejected { retry_id, .. } => Some(retry_id.clone()),
                            _ => None,
                        });
                if let Some(rejection_id) = rejection {
                    self.send(Msg::RetryPrompt { rejection_id });
                }
            }
            Action::ToggleExpand => {
                if self.mode == ScreenMode::Fullscreen {
                    let now = self.state.connection.now();
                    let banner_rows = fullscreen_banner_rows(
                        &self.state,
                        self.last_width,
                        self.page_rows,
                        self.theme,
                    );
                    refold_with_banner(
                        &mut self.renderer,
                        &mut self.state,
                        now,
                        self.last_width,
                        self.page_rows,
                        self.theme,
                        banner_rows,
                        |renderer| renderer.set_expand_all(!renderer.expand_all()),
                    );
                } else {
                    let on = !self.renderer.expand_all();
                    self.renderer.set_expand_all(on);
                    self.send(Msg::Notice {
                        text: if on {
                            "tool calls expand from now on; what is printed stays as it is"
                        } else {
                            "tool calls fold again"
                        }
                        .to_string(),
                        error: false,
                    });
                }
                self.dirty = true;
            }
            Action::ToggleShell => {
                self.view.clear_agent_focus();
                self.state.home_sel = None;
                self.state.home_on = false;
                self.state.home_return = None;
                self.state.home_return_rev = None;
                self.state.composer.editor_mut().toggle_shell();
                self.dirty = true;
            }
            Action::OpenAgents => self.push(Overlay::Agents),
            Action::OpenSessions => self.push(Overlay::Sessions),
            Action::OpenModels => self.push(Overlay::Models),
            Action::OpenPalette => self.push(Overlay::Palette),
            Action::OpenHelp => self.push(Overlay::Help),
            Action::StopAgent => {
                let panel = agents::panel(&self.state);
                let row = self
                    .view
                    .active_agent_index(&self.state, &panel)
                    .and_then(|idx| panel.agents.get(idx));
                let label = row
                    .map(|row| {
                        if row.kind == agents::RowKind::Shell && !row.title.is_empty() {
                            format!("$ {}", row.title)
                        } else {
                            row.name.clone()
                        }
                    })
                    .unwrap_or_default();
                self.send(Msg::AskStop {
                    tasks: row
                        .and_then(agents::AgentRow::stoppable)
                        .map(|id| vec![id.to_owned()])
                        .unwrap_or_default(),
                    label,
                });
            }
            Action::StopAgents => {
                let panel = agents::panel(&self.state);
                let mut tasks = Vec::new();
                let mut subs = 0usize;
                let mut shells = 0usize;
                for row in &panel.agents {
                    if let Some(id) = row.stoppable() {
                        tasks.push(id.to_owned());
                        match row.kind {
                            agents::RowKind::Agent => subs += 1,
                            agents::RowKind::Shell => shells += 1,
                        }
                    }
                }
                let label = match (subs, shells) {
                    (1, 0) => "1 subagent".to_owned(),
                    (n, 0) => format!("{n} subagents"),
                    (0, 1) => "1 background command".to_owned(),
                    (0, n) => format!("{n} background commands"),
                    (s, b) => format!("{} background tasks ({s} subagent, {b} bg)", s + b),
                };
                self.send(Msg::AskStop { tasks, label });
            }
            Action::StopAnswer(yes) => self.send(Msg::AnswerStop { yes }),
            Action::Back => match self.view.back(&self.state) {
                BackOutcome::DismissedPopup | BackOutcome::LeftAgents => {
                    self.dirty = true;
                }
                BackOutcome::PopOverlay => {
                    self.send(Msg::PopOverlay);
                }
                BackOutcome::LeaveChild(parent) => {
                    self.switch_session(parent);
                    self.view.clear_agent_focus();
                    self.dirty = true;
                }
                BackOutcome::Nothing => {}
            },
            Action::HomeMove(delta) => self.send(Msg::HomeMove { delta }),
            Action::HomeClear => self.send(Msg::HomeClear),
            Action::HomeOpen => {
                self.send(Msg::HomeOpen);
                self.view.popup = None;
            }
            Action::Up => self.move_row(-1),
            Action::Down => self.move_row(1),
            Action::ScrollUp => self.scroll(-1),
            Action::ScrollDown => self.scroll(1),
            Action::Left => self.edit_if_nonempty(|editor| editor.move_left()),
            Action::Right => self.edit_if_nonempty(|editor| editor.move_right()),
            Action::Home => self.edit_if_nonempty(|editor| editor.move_home()),
            Action::End => {
                self.edit_if_nonempty(|editor| editor.move_end());
                if !self.state.scroll.following() {
                    self.send(Msg::FollowTranscript);
                }
            }
            Action::SelectLeft => self.edit_if_nonempty(|editor| editor.select_left()),
            Action::SelectRight => self.edit_if_nonempty(|editor| editor.select_right()),
            Action::SelectUp => self.edit_if_nonempty(|editor| editor.select_up()),
            Action::SelectDown => self.edit_if_nonempty(|editor| editor.select_down()),
            Action::SelectHome => self.edit_if_nonempty(|editor| editor.select_home()),
            Action::SelectEnd => self.edit_if_nonempty(|editor| editor.select_end()),
            Action::SelectAll => self.edit_if_nonempty(|editor| editor.select_all()),
            Action::DeleteBackward => self.delete_backward(),
            Action::DeleteForward => self.edit_if_nonempty(|editor| editor.delete_forward()),
            Action::Insert(value) => self.insert(value),
            Action::PopupAccept => {
                let popup = self.view.popup.take();
                let accepted = popup
                    .as_ref()
                    .is_some_and(|popup| composer::accept(&mut self.state, popup));
                let slash = popup.is_some_and(|popup| popup.kind != composer::PopupKind::Mention);
                if accepted && !slash {
                    self.view.popup_dismissed = false;
                    self.refresh_popup();
                } else {
                    self.view.popup_dismissed = true;
                }
                self.dirty = true;
            }
            Action::PopupDismiss => {
                self.view.popup = None;
                self.view.popup_dismissed = true;
                self.dirty = true;
            }
            Action::PopupPrevious => {
                if let Some(popup) = &mut self.view.popup {
                    popup.move_selection(-1);
                }
                self.dirty = true;
            }
            Action::PopupNext => {
                if let Some(popup) = &mut self.view.popup {
                    popup.move_selection(1);
                }
                self.dirty = true;
            }
            Action::FormNext => self.focus_form(1),
            Action::FormPrevious => self.focus_form(-1),
            // Enter answers the focused question and moves to the next one;
            // on the last it submits the form.
            Action::FormSubmit => {
                if let Some(form_id) = self.form_id() {
                    self.state.requests.pick_form_option(&form_id);
                    if self.state.requests.form_at_last(&form_id) {
                        self.send(Msg::ReplyForm { form_id });
                    } else {
                        self.state.requests.focus_form(&form_id, 1);
                    }
                }
                self.dirty = true;
            }
            Action::FormCancel => {
                if let Some(form_id) = self.form_id() {
                    self.send(Msg::CancelForm { form_id });
                }
                self.dirty = true;
            }
            Action::FormToggle => {
                if let Some(form_id) = self.form_id() {
                    self.state.requests.toggle_form(&form_id);
                }
                self.dirty = true;
            }
            Action::FormChoose(digit) => {
                if let Some(form_id) = self.form_id() {
                    let choices = self.state.requests.form_choices(&form_id);
                    if digit == 0 && choices > 0 && !self.state.requests.form_typing(&form_id) {
                        self.send(Msg::CancelForm { form_id });
                    } else if self
                        .state
                        .requests
                        .choose_form(&form_id, usize::from(digit))
                    {
                        // One question answered by one pick needs no enter;
                        // a pick on an earlier question moves to the next.
                        let multi = matches!(
                            self.state.requests.focused_field(&form_id),
                            Some(plasma_protocol::FormField::Multiselect { .. })
                        );
                        if self.state.requests.form_single_choice(&form_id) {
                            self.send(Msg::ReplyForm { form_id });
                        } else if !multi && !self.state.requests.form_at_last(&form_id) {
                            self.state.requests.focus_form(&form_id, 1);
                        }
                    } else {
                        self.state
                            .requests
                            .insert_form(&form_id, char::from(b'0' + digit));
                    }
                }
                self.dirty = true;
            }
            Action::FormOption(delta) => {
                if let Some(form_id) = self.form_id() {
                    self.state.requests.move_form_option(&form_id, delta);
                }
                self.dirty = true;
            }
            Action::OpenChild | Action::OverlayAccept => {
                if action == Action::OpenChild && self.view.agent_focus_active(&self.state) {
                    let panel = agents::panel(&self.state);
                    if let Some(row) = self
                        .view
                        .active_agent_index(&self.state, &panel)
                        .and_then(|idx| panel.agents.get(idx))
                        && row.kind == agents::RowKind::Shell
                        && let Some(task_id) = row.task_id.clone()
                    {
                        self.open_shell_view(task_id);
                        return;
                    }
                }
                // The runtime owns these drill-downs to keep the session breadcrumb trail updated.
                if let Some(target) = self.view.agent_open_target(&self.state, &action) {
                    if let Some(id) = target {
                        if let Some(task_id) = id.strip_prefix("task:") {
                            let task_id = task_id.to_owned();
                            if !self.state.overlays.is_empty() {
                                self.send(Msg::PopOverlay);
                            }
                            self.open_shell_view(task_id);
                        } else {
                            self.open_session(id);
                        }
                    }
                    return;
                }
                // Record the session left behind in the breadcrumb trail when a list opens a new one.
                // Jumping between unrelated roots via `/sessions` rebuilds the trail from the target's lineage.
                let overlay_kind = self.state.overlays.top_surface().map(|s| s.kind());
                let prev = self.state.active_session().map(str::to_owned);
                self.send(Msg::OverlayAccept);
                if let Some(cur) = self.state.active_session().map(str::to_owned)
                    && prev.as_deref() != Some(cur.as_str())
                {
                    if overlay_kind == Some(Overlay::Sessions) {
                        self.view.trail = Trail::for_session(&self.state, &cur);
                    } else {
                        self.view.trail.enter(prev.as_deref(), &cur);
                    }
                }
            }
            Action::Sideways(delta) => self.send(Msg::OverlaySideways { delta }),
            Action::OverlayScope => self.send(Msg::SessionsScope),
            Action::HistoryPrevious => self.edit_with_history(|editor| editor.history_previous()),
            Action::HistoryNext => self.edit_with_history(|editor| editor.history_next()),
        }
    }

    fn edit(&mut self, apply: impl FnOnce(&mut plasma_tui_core::Editor)) {
        let was_empty = self.state.composer.draft().is_empty();
        apply(self.state.composer.editor_mut());
        if was_empty && !self.state.composer.draft().is_empty() {
            self.state.home_sel = None;
            self.state.home_on = false;
            self.state.home_return = None;
            self.state.home_return_rev = None;
        }
        self.view.agent_focus = None;
        self.view.popup_dismissed = false;
        self.refresh_popup();
        self.dirty = true;
    }

    fn edit_if_nonempty(&mut self, apply: impl FnOnce(&mut plasma_tui_core::Editor)) {
        if self.state.composer.draft().is_empty() {
            if self.view.agent_focus.take().is_some() {
                self.dirty = true;
            }
            return;
        }
        self.edit(apply);
    }

    fn edit_with_history(&mut self, apply: impl FnOnce(&mut plasma_tui_core::Editor)) {
        if self.state.composer.draft().is_empty()
            && self.state.composer.editor().history().is_empty()
        {
            if self.view.agent_focus.take().is_some() {
                self.dirty = true;
            }
            return;
        }
        self.edit(apply);
    }

    fn insert(&mut self, value: char) {
        let context = self.context();
        if context.form && !context.guard {
            if let Some(form_id) = self.form_id() {
                self.state.requests.insert_form(&form_id, value);
            }
            self.dirty = true;
            return;
        }
        if context.overlay {
            let empty_filter = self
                .state
                .overlays
                .top_surface()
                .is_some_and(|surface| surface.filter().is_empty());
            let overlay_shortcut = empty_filter
                && match self.state.overlays.top() {
                    Some(Overlay::Sessions) => value == 'r',
                    Some(Overlay::Agents) => matches!(value, 'x' | 'r'),
                    _ => false,
                };
            if overlay_shortcut {
                self.send(Msg::OverlayKey { key: value });
            } else {
                self.filter_push(value);
            }
            return;
        }
        self.state.home_sel = None;
        self.state.home_on = false;
        self.state.home_return = None;
        self.state.home_return_rev = None;
        self.edit(|editor| editor.insert_char(value));
    }

    fn delete_backward(&mut self) {
        let context = self.context();
        if context.form && !context.guard {
            if let Some(form_id) = self.form_id() {
                self.state.requests.backspace_form(&form_id);
            }
            self.dirty = true;
            return;
        }
        if context.overlay {
            self.filter_pop();
            return;
        }
        self.edit_if_nonempty(|editor| editor.delete_backward());
    }

    fn filter_push(&mut self, value: char) {
        use plasma_tui_core::Overlay;
        match self.state.overlays.top() {
            Some(Overlay::Form) => return self.send(Msg::FormInsert { value }),
            Some(Overlay::Mcp | Overlay::Import | Overlay::Questions) => {
                return self.send(Msg::OverlayKey { key: value });
            }
            Some(overlay) if !overlay.filterable() => return,
            None => return,
            Some(_) => {}
        }
        let filter = format!(
            "{}{value}",
            self.state
                .overlays
                .top_surface()
                .map_or("", plasma_tui_core::Surface::filter)
        );
        self.send(Msg::OverlayFilter { filter });
    }

    fn filter_pop(&mut self) {
        match self.state.overlays.top() {
            Some(plasma_tui_core::Overlay::Form) => return self.send(Msg::FormBackspace),
            Some(overlay) if !overlay.filterable() => return,
            None => return,
            Some(_) => {}
        }
        let mut filter = self
            .state
            .overlays
            .top_surface()
            .map_or(String::new(), |surface| surface.filter().to_string());
        if let Some((idx, _)) = unicode_segmentation::UnicodeSegmentation::grapheme_indices(
            filter.as_str(),
            true,
        )
        .next_back()
        {
            filter.truncate(idx);
        }
        self.send(Msg::OverlayFilter { filter });
    }

    fn move_row(&mut self, delta: isize) {
        if !self.state.overlays.is_empty() {
            self.send(Msg::OverlayMove { delta });
            return;
        }
        if self.context().agents {
            self.move_agent(delta);
            return;
        }
        // Down from the last line of the draft (when not browsing history)
        // moves focus into the agents panel while preserving the draft.
        if delta > 0 && self.view.step_down_into_agents(&self.state) {
            self.dirty = true;
            return;
        }
        if delta < 0 {
            self.edit_with_history(|editor| editor.move_up_or_history());
        } else {
            self.edit_with_history(|editor| editor.move_down_or_history());
        }
    }

    fn scroll(&mut self, delta: isize) {
        if !self.state.overlays.is_empty() {
            self.send(Msg::OverlayMove { delta });
            return;
        }
        if self.form_id().is_some() {
            self.focus_form(delta);
        }
    }

    fn effective_page_rows(&self) -> usize {
        if self.page_rows > 0 {
            self.page_rows
        } else {
            usize::from(layout::inline_height(self.last_height).saturating_sub(1)).max(1)
        }
    }

    fn scroll_transcript(&mut self, delta: isize) {
        if self.mode == ScreenMode::Inline && !self.history_view {
            if delta >= 0 || self.state.active_session().is_none() {
                return;
            }
            self.history_view = true;
            if self.page_rows == 0 {
                self.page_rows = self.effective_page_rows();
            }
            while self.state.overlays.pop().is_some() {}
            let now = self.state.connection.now();
            let _ = fullscreen_tail(
                &mut self.renderer,
                &mut self.state,
                now,
                self.last_width,
                self.page_rows,
                self.theme,
            );
        }
        self.send(Msg::ScrollTranscript { delta });
        if self.state.scroll.at_top() {
            self.send(Msg::LoadOlder);
        }
    }

    fn form_id(&self) -> Option<String> {
        self.state
            .requests
            .form_in(&self.state.request_scope())
            .map(|form| form.id.clone())
    }

    fn focus_form(&mut self, delta: isize) {
        if let Some(form_id) = self.form_id() {
            self.state.requests.focus_form(&form_id, delta);
        }
        self.dirty = true;
    }

    fn push(&mut self, overlay: Overlay) {
        self.view.clear_agent_focus();
        self.send(Msg::PushOverlay { overlay });
    }

    fn refresh_popup(&mut self) {
        // Ask for files once per `@` query; the answer refreshes the popup.
        let query = composer::mention_query(&self.state);
        if query != self.view.file_query {
            if let Some(query) = &query {
                self.effects.push(Effect::FindFiles {
                    query: query.clone(),
                });
                self.state.catalog.files.requested = Some(query.clone());
            }
            self.view.file_query = query;
        }
        if self.view.popup.is_none() && self.view.popup_dismissed {
            return;
        }
        let selected = self
            .view
            .popup
            .as_ref()
            .filter(|popup| popup.items.len() > 1)
            .map_or(0, |popup| popup.selected);
        let previous = self
            .view
            .popup
            .as_ref()
            .map(|popup| (popup.kind, popup.start, popup.query.clone()));
        let popup = composer::popup(&self.state, selected);
        self.view.popup = popup.map(|mut popup| {
            let same = previous.as_ref().is_some_and(|(kind, start, query)| {
                *kind == popup.kind && *start == popup.start && *query == popup.query
            });
            if !same {
                popup.selected = 0;
            }
            popup
        });
    }

    fn move_agent(&mut self, delta: isize) {
        self.view.move_agent(&self.state, delta);
        self.dirty = true;
    }

    fn open_shell_view(&mut self, task_id: String) {
        let mut view = crate::shell_view::ShellView::new(task_id);
        let log = self
            .state
            .tasks
            .task(&view.task_id)
            .and_then(|task| task.log.as_deref());
        let _ = view.refresh(log);
        self.shell_view = Some(view);
        self.history_view = false;
        self.view.popup = None;
        self.view.popup_dismissed = true;
        self.dirty = true;
    }

    fn open_session(&mut self, session_id: String) {
        self.view
            .trail
            .enter(self.state.active_session(), &session_id);
        self.switch_session(session_id);
        self.view.popup = None;
        self.view.popup_dismissed = true;
        self.view.clear_agent_focus();
    }

    fn switch_session(&mut self, session_id: String) {
        self.view.popup_dismissed = false;
        self.send(Msg::SelectSession { session_id });
    }

    /// Apply one reducer message and react to the transitions it implies.
    /// Sessions, request queues and the title marker all move through here, so
    /// an overlay selection behaves exactly like a direct switch.
    fn reduce(&mut self, msg: Msg) -> Vec<Effect> {
        let pending_before = pending(&self.state);
        let active_before = self.state.active_session().map(str::to_string);
        let reasoning_before = active_before
            .as_deref()
            .is_some_and(|id| self.state.overlays.reasoning_visible(id));
        let older_ids: BTreeSet<String> = match &msg {
            Msg::OlderMessagesLoaded {
                session_id,
                messages,
                ..
            } if self.mode == ScreenMode::Inline
                && self.state.active_session() == Some(session_id.as_str()) =>
            {
                messages
                    .iter()
                    .map(|message| {
                        plasma_tui_core::transcript::TranscriptMessage::from_wire(message).id
                    })
                    .collect()
            }
            _ => BTreeSet::new(),
        };
        let had_invalid_payload = self.state.connection.invalid_known_payload();
        let refresh_shell = matches!(
            &msg,
            Msg::TasksLoaded { .. }
        ) || matches!(&msg, Msg::Event(e) if e.event_type == "task.updated");
        let effects = update_preserving_agent_selection(&mut self.state, msg);
        if refresh_shell
            && let Some(view) = self.shell_view.as_mut()
        {
            let log = self
                .state
                .tasks
                .task(&view.task_id)
                .and_then(|task| task.log.as_deref());
            let _ = view.refresh(log);
        }
        if !had_invalid_payload && self.state.connection.invalid_known_payload() {
            self.log
                .event("event stream loss: reason=invalid_known_payload");
        }
        if !older_ids.is_empty() {
            let ids = self
                .state
                .blocks()
                .into_iter()
                .filter(|block| older_ids.contains(&block.id.message_id))
                .map(|block| block.id.clone())
                .collect::<Vec<_>>();
            self.renderer.mark_committed(&ids);
        }
        let pending_after = pending(&self.state);
        if pending_after > pending_before {
            self.ring_bell();
            self.write_title(true);
        } else if pending_after == 0 && pending_before > 0 {
            self.write_title(false);
        }
        let active_after = self.state.active_session().map(str::to_string);
        if active_after == active_before
            && let Some(session_id) = active_after.as_deref()
        {
            let reasoning_after = self.state.overlays.reasoning_visible(session_id);
            if reasoning_after != reasoning_before {
                self.reasoning_touched.insert(session_id.to_string());
                if reasoning_after {
                    // Reasoning that finished while hidden is history: it is never
                    // written below newer output. Only reasoning from now on shows.
                    self.renderer
                        .mark_committed(&transcript::revealed_reasoning(&self.state));
                }
            }
        }
        if active_after != active_before {
            self.view.agent_focus = None;
            self.view.agent_scroll = 0;
            if active_after.is_none() {
                self.view.trail = Trail::default();
            }
            terminal::record_tmux_session(active_after.as_deref());
            self.history_view = false;
            self.shell_view = None;
            if active_before.is_some() {
                self.banner_committed = false;
                self.banner_visible = true;
            }
            self.state.history_prepended = false;
            self.renderer.reset();
            self.emitted = None;
            self.reemit_all = false;
            self.view.popup = None;
            // `session.thinking` from `[tui]` is the default for a session
            // this process has not toggled yet. An explicit toggle wins and is
            // never overwritten by a later switch.
            if let Some(session_id) = &active_after
                && !self.reasoning_touched.contains(session_id)
            {
                self.state
                    .overlays
                    .set_reasoning_visible(session_id, self.reasoning_default);
            }
            // A deliberate switch clears the old transcript. The first session
            // of a launch never does: the operator's shell history stays.
            if active_before.is_some() && self.mode == ScreenMode::Inline {
                let _ = self.terminal.clear_scrollback();
            }
        }
        effects
    }

    fn send(&mut self, msg: Msg) {
        let effects = self.reduce(msg);
        self.effects.extend(effects);
        self.refresh_popup();
        self.dirty = true;
    }

    fn on_message(&mut self, msg: Msg) {
        let location_loaded = matches!(&msg, Msg::LocationLoaded(_));
        let is_stats = matches!(&msg, Msg::SystemStatsLoaded { .. });
        let stats_before = is_stats.then(|| self.state.footer().system_stats);
        if let Msg::Event(event) = &msg {
            self.log.session_event(event);
        }
        if let Msg::LocationLoaded(info) = &msg {
            self.location = Some(LocationQuery::directory(info.directory.clone()));
        }
        let effects = self.reduce(msg);
        self.effects.extend(effects);
        if location_loaded {
            // Catalogue reads use the resolved directory, so they start after
            // the first location read rather than racing it.
            self.start_catalog();
            self.poll_system_stats();
        }
        self.refresh_popup();
        if !is_stats || stats_before != Some(self.state.footer().system_stats) {
            self.dirty = true;
        }
    }

    fn poll_system_stats(&mut self) {
        let Some(directory) = self.state.location.directory().map(str::to_owned) else {
            return;
        };
        if self.stats_directory.as_deref() != Some(directory.as_str()) {
            if let Some(task) = self.stats_task.take() {
                task.abort();
            }
            self.stats_directory = Some(directory.clone());
            self.stats_polled = None;
        }
        if !self.focused && self.stats_polled.is_some() {
            return;
        }
        if self
            .stats_task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return;
        }
        if self
            .stats_polled
            .is_some_and(|at| at.elapsed() < STATS_POLL)
        {
            return;
        }
        self.stats_polled = Some(Instant::now());
        let tx = self.effect_tx.clone();
        let sampler = Arc::clone(&self.stats_sampler);
        self.stats_task = Some(tokio::spawn(async move {
            let stats = {
                let mut guard = sampler.lock().await;
                guard.sample(std::path::Path::new(&directory)).await
            };
            let _ = tx.send(Msg::SystemStatsLoaded {
                directory,
                stats,
                sampled_at: now_ms(),
            });
        }));
    }

    /// Start catalogue reads once the location resolves.
    fn start_catalog(&mut self) {
        if !self.state.catalog.models.loaded {
            self.state.catalog.models.begin();
            self.effects.push(Effect::FetchModels);
        }
        if !self.state.catalog.agents.loaded {
            self.state.catalog.agents.begin();
            self.effects.push(Effect::FetchAgents);
        }
        if !self.state.catalog.commands.loaded {
            self.state.catalog.commands.begin();
            self.effects.push(Effect::FetchCommands);
        }
        if !self.state.sessions.loaded() {
            self.state.sessions.begin();
            self.effects.push(Effect::FetchSessions { limit: 50 });
        }
        if self.state.home_visible() {
            let effects = plasma_tui_core::home::effects(&mut self.state);
            self.effects.extend(effects);
        }
    }

    /// Advance the clock. Returns whether a clock moves on screen.
    fn on_tick(&mut self) -> bool {
        if terminal::stop_requested() {
            self.quit = true;
            return false;
        }
        let now = now_ms();
        let notice_before = self.state.displayed_notice().cloned();
        let retry = self.state.retry_notice().cloned();
        let effects = self.reduce(Msg::Tick { now });
        self.dirty |= retry.as_ref() != self.state.retry_notice();
        self.effects.extend(effects);
        self.dirty |= notice_before.as_ref() != self.state.displayed_notice();
        self.poll_system_stats();
        let mut shell_live = false;
        if let Some(view) = self.shell_view.as_mut() {
            let task = self.state.tasks.task(&view.task_id);
            let log = task.and_then(|task| task.log.as_deref());
            if view.refresh_throttled(log, now) {
                self.dirty = true;
            }
            shell_live = crate::shell_view::stoppable(task);
            if shell_live {
                self.dirty = true;
            }
        }
        let redraws = tick_redraws(&self.state) || shell_live;
        if redraws {
            self.dirty = true;
        }
        redraws
    }

    fn spawn_effects(&mut self) {
        for effect in std::mem::take(&mut self.effects) {
            match effect {
                Effect::SetScreen { mode } => {
                    self.set_screen(mode);
                    continue;
                }
                Effect::Quit => {
                    self.quit = true;
                    continue;
                }
                Effect::ClearScreen => {
                    self.clear_screen();
                    continue;
                }
                Effect::PersistSettings(settings) => {
                    self.apply_settings(&settings);
                    if let Err(error) = crate::state::save_settings(&settings) {
                        self.log.event(&format!("settings not saved: {error}"));
                        self.send(Msg::Notice {
                            text: format!("settings not saved: {error}"),
                            error: true,
                        });
                    }
                    continue;
                }
                _ => {}
            }
            if wiring::is_ordered(&effect) {
                let _ = self.ordered_tx.send((effect, self.location.clone()));
                continue;
            }
            let key = wiring::coalesce_key(&effect);
            if let Some(k) = &key {
                let mut busy = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(again) = busy.get_mut(k) {
                    *again = true;
                    continue;
                }
                busy.insert(k.clone(), false);
            }
            let client = Arc::clone(&self.client);
            let location = self.location.clone();
            let tx = self.effect_tx.clone();
            let inflight = Arc::clone(&self.inflight);
            tokio::spawn(async move {
                loop {
                    let msg = wiring::execute(&client, location.as_ref(), effect.clone()).await;
                    let _ = tx.send(msg);
                    let Some(k) = &key else { break };
                    if !rerun(&inflight, k) {
                        break;
                    }
                }
            });
        }
    }

    /// Leave the current screen and enter `mode`; `None` toggles. Leaving
    /// fullscreen prints nothing: the inline view writes the recent page to
    /// scrollback itself.
    fn set_screen(&mut self, mode: Option<ScreenMode>) {
        let next = mode.unwrap_or(match self.mode {
            ScreenMode::Fullscreen => ScreenMode::Inline,
            ScreenMode::Inline => ScreenMode::Fullscreen,
        });
        if next == self.mode {
            return;
        }
        let setup = self.terminal.setup();
        let guard = terminal::lock_io();
        self.terminal.restore();
        let started = TerminalSession::start_with_setup(setup, next).or_else(|error| {
            self.log
                .event(&format!("could not enter {next:?}: {error}"));
            TerminalSession::start_with_setup(setup, self.mode)
        });
        match started {
            Ok(session) => {
                if session.mode() == next {
                    self.mode = next;
                    self.history_view = false;
                }
                self.terminal = session;
            }
            Err(error) => {
                self.log
                    .event(&format!("could not restore the screen: {error}"));
                self.quit = true;
                return;
            }
        }
        drop(guard);
        // The main screen still holds the page the first inline phase
        // committed; clear it so the re-emitted page is not a second copy.
        if next == ScreenMode::Inline && self.mode == next {
            let _ = self.terminal.clear_scrollback();
        }
        self.renderer.reset();
        self.page_rows = 0;
        self.emitted = None;
        self.banner_committed = false;
        self.banner_visible = true;
        self.state.scroll.follow();
        self.state.screen = self.mode;
        self.dirty = true;
    }

    /// Clear the terminal and its scrollback for `/clear`.
    fn clear_screen(&mut self) {
        let _ = self.terminal.clear_scrollback();
        self.renderer.reset();
        self.page_rows = 0;
        self.emitted = None;
        self.banner_committed = false;
        self.banner_visible = true;
        self.dirty = true;
    }

    /// Apply stored settings that take effect without a restart: the theme
    /// and the reasoning default for sessions opened from now on.
    fn apply_settings(&mut self, settings: &plasma_tui_core::Settings) {
        let theme = themed(self.theme, settings);
        if theme != self.theme {
            self.theme = theme;
            self.renderer.set_theme(theme);
            ratatui::crossterm::style::force_color_output(theme.color_tier() != ColorTier::Mono);
        }
        if let Some(thinking) = settings.thinking {
            self.reasoning_default = thinking;
        }
        self.dirty = true;
    }

    fn draw(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        self.renderer
            .set_compact(self.state.settings.compact_tools());
        let drawn = self
            .terminal
            .begin_frame(size)
            .and_then(|()| match self.mode {
                ScreenMode::Fullscreen => self.draw_fullscreen(size),
                ScreenMode::Inline => self.draw_inline(size),
            });
        self.terminal.end_frame()?;
        drawn
    }

    /// Drives the footer's `new output` marker: it turns on when output
    /// arrived while the view could not show it, and turns off once the view
    /// is caught up again.
    fn note_output(&mut self, grew: bool, caught_up: bool) {
        if caught_up {
            self.attention = false;
        } else if grew {
            self.attention = true;
        }
    }

    fn welcome_banner(&self, width: u16, max_height: u16) -> Vec<Line<'static>> {
        crate::home::welcome_lines_in(
            &self.state,
            wiring::VERSION
                .split_once('+')
                .map_or(wiring::VERSION, |(v, _)| v),
            now_ms(),
            width,
            max_height,
            self.theme,
        )
    }

    fn draw_shell_view(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        let width = size.width;
        let now = self.state.connection.now();
        let theme = self.theme;
        let Some(task_id) = self.shell_view.as_ref().map(|view| view.task_id.clone()) else {
            return Ok(());
        };
        let task = self.state.tasks.task(&task_id).cloned();
        let running = crate::shell_view::stoppable(task.as_ref());
        let view_height = match self.mode {
            ScreenMode::Fullscreen => size.height,
            ScreenMode::Inline => layout::inline_height(size.height),
        };
        let header = crate::shell_view::header_line(task.as_ref(), &task_id, now, width, theme);
        let (body_lines, scroll_offset, following, body_h) = {
            let Some(view) = self.shell_view.as_mut() else {
                return Ok(());
            };
            let _ = view.refresh_throttled(task.as_ref().and_then(|t| t.log.as_deref()), now);
            let show_latest = !view.scroll.following() && view_height >= 4;
            let body_h = view_height
                .saturating_sub(2)
                .saturating_sub(u16::from(show_latest));
            let lines = view.render_body(task.as_ref(), now, width, usize::from(body_h), theme);
            (lines, view.scroll.offset(), view.scroll.following(), body_h)
        };
        let footer = if let Some(ask) = &self.state.stop_ask {
            layout::clip_line(
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(
                        format!("stop {}? y/n", crate::sanitise::one_line(&ask.label)),
                        theme.style(TextRole::Waiting),
                    ),
                ]),
                width,
                theme,
            )
        } else if let Some(notice) = self.state.displayed_notice() {
            let role = if notice.error {
                TextRole::FeedbackError
            } else {
                TextRole::Info
            };
            layout::clip_line(
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(crate::sanitise::one_line(&notice.text), theme.style(role)),
                ]),
                width,
                theme,
            )
        } else {
            crate::shell_view::footer_line(running, following, width, theme)
        };

        self.banner_visible = false;
        self.page_rows = usize::from(body_h.max(1));

        self.terminal.terminal_mut().draw(|frame| {
            let area = frame.area();
            if let Some(background) = theme.background() {
                frame
                    .buffer_mut()
                    .set_style(area, ratatui::style::Style::default().bg(background));
            }
            if area.height == 0 {
                return;
            }
            frame.render_widget(
                Paragraph::new(header),
                Rect::new(area.x, area.y, area.width, 1),
            );
            let show_latest = scroll_offset > 0 && area.height >= 4;
            let body_height = area
                .height
                .saturating_sub(u16::from(area.height > 1) + 1)
                .saturating_sub(u16::from(show_latest));
            if body_height > 0 {
                let body = Rect::new(area.x, area.y + 1, area.width, body_height);
                frame.render_widget(Paragraph::new(body_lines), body);
            }
            if show_latest {
                let rule_rect = Rect::new(area.x, area.bottom() - 2, area.width, 1);
                frame.render_widget(
                    Paragraph::new(layout::latest_rule(scroll_offset, area.width, theme)),
                    rule_rect,
                );
            }
            if area.height > 1 {
                frame.render_widget(
                    Paragraph::new(footer),
                    Rect::new(area.x, area.bottom() - 1, area.width, 1),
                );
            }
        })?;
        Ok(())
    }

    fn draw_fullscreen(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        let width = size.width;
        self.last_width = width;
        self.last_height = size.height;
        if self.shell_view.is_some() {
            return self.draw_shell_view(size);
        }
        let now = self.state.connection.now();
        let panel = agents::panel(&self.state);
        let mut screen = self.screen(Vec::new(), width, size.height, &panel);

        let area = Rect::new(0, 0, width, size.height);
        let view = layout::viewport_with_pending(
            area,
            u16::try_from(screen.prompt.len()).unwrap_or(1),
            u16::try_from(screen.request.len()).unwrap_or(0),
            screen.live.is_some(),
            u16::try_from(screen.agents.len()).unwrap_or(0),
            u16::try_from(screen.pending.len()).unwrap_or(0),
        );
        let avail_tail = view
            .tail
            .height
            .saturating_sub(u16::from(screen.breadcrumb.is_some()));
        let height = tail_height_after_todos(avail_tail, screen.todos.len());
        let theme = self.theme;
        let banner = if !self.state.home_visible() {
            self.welcome_banner(area.width, u16::try_from(height).unwrap_or(u16::MAX))
        } else {
            Vec::new()
        };
        let (tail, banner_visible) = fullscreen_tail_with_banner(
            &mut self.renderer,
            &mut self.state,
            now,
            width,
            height,
            theme,
            banner,
        );
        let grew = self.tail_rows.0 == width && tail.rows > self.tail_rows.1;
        self.note_output(grew, self.state.scroll.following() && self.focused);
        self.tail_rows = (width, tail.rows);
        self.page_rows = height;
        screen.tail = tail.lines;
        if self.state.home_visible() {
            screen.tail = self.home_tail(&screen, area);
            screen.tail_from_top = true;
            self.banner_visible = false;
        } else {
            screen.tail_from_top = tail.rows <= height;
            self.banner_visible = banner_visible;
        }
        if !self.state.scroll.following() {
            screen.rule = Some(layout::latest_rule(
                self.state.scroll.offset(),
                width,
                theme,
            ));
        }
        self.terminal
            .terminal_mut()
            .draw(|frame| render_screen(frame, &screen, theme))?;
        Ok(())
    }

    fn draw_inline(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        let width = size.width;
        self.last_width = width;
        self.last_height = size.height;
        let active = self.state.active_session().map(str::to_string);
        let now = self.state.connection.now();
        if self.shell_view.is_some() {
            self.terminal.clear_top()?;
            return self.draw_shell_view(size);
        }
        if self.history_view {
            self.banner_visible = false;
            self.terminal.clear_top()?;
            let height = layout::inline_height(size.height);
            self.page_rows = usize::from(height.saturating_sub(1));
            let tail = fullscreen_tail(
                &mut self.renderer,
                &mut self.state,
                now,
                width,
                self.page_rows,
                self.theme,
            );
            let grew = self.tail_rows.0 == width && tail.rows > self.tail_rows.1;
            self.note_output(grew, self.state.scroll.following() && self.focused);
            self.tail_rows = (width, tail.rows);
            let hint = overlays::fit_key_hints(
                &[
                    ("history".to_string(), ""),
                    (
                        format!("{}{}", self.theme.up(), self.theme.down()),
                        "scroll",
                    ),
                    ("esc".to_string(), "back"),
                ],
                width,
                self.theme,
            );
            let theme = self.theme;
            self.terminal.terminal_mut().draw(|frame| {
                let area = frame.area();
                if let Some(background) = theme.background() {
                    frame
                        .buffer_mut()
                        .set_style(area, ratatui::style::Style::default().bg(background));
                }
                let body = Rect {
                    height: area.height.saturating_sub(1),
                    ..area
                };
                frame.render_widget(Paragraph::new(tail.lines), body);
                frame.render_widget(
                    Paragraph::new(hint),
                    Rect {
                        y: area.bottom().saturating_sub(1),
                        height: 1,
                        ..area
                    },
                );
            })?;
            return Ok(());
        }

        // A DEC scrolling region needs two rows above the viewport.
        // Keep blocks in the live tail until there is room to commit them.
        let inline = layout::inline_height(size.height);
        let above = size.height.saturating_sub(inline);
        let can_commit = above >= 2;
        let panel = agents::panel(&self.state);
        let preview = self.screen(Vec::new(), width, inline, &panel);
        let preview_view = layout::viewport_with_pending(
            Rect::new(0, 0, width, inline),
            u16::try_from(preview.prompt.len()).unwrap_or(1),
            u16::try_from(preview.request.len()).unwrap_or(0),
            preview.live.is_some(),
            u16::try_from(preview.agents.len()).unwrap_or(0),
            u16::try_from(preview.pending.len()).unwrap_or(0),
        );
        let avail_tail = preview_view
            .tail
            .height
            .saturating_sub(u16::from(preview.breadcrumb.is_some()));
        let tail_budget = tail_height_after_todos(avail_tail, preview.todos.len());
        let page = if !can_commit {
            None
        } else if self.reemit_all {
            reemit(&mut self.renderer, &self.state, now, width)
        } else if self.emitted != active
            && active.is_some()
            && active
                .as_deref()
                .is_some_and(|session_id| self.state.transcript.is_loaded(session_id))
        {
            emission(&mut self.renderer, &self.state, now, width)
        } else {
            None
        };
        if let Some(page) = page {
            self.reemit_all = false;
            if !page.rows.is_empty() {
                if !self.banner_committed && !self.state.home_visible() {
                    let banner = self.welcome_banner(width, above.max(1));
                    let mut after = Vec::with_capacity(page.rows.len() + 1);
                    if !banner.is_empty() {
                        after.push(Line::default());
                    }
                    after.extend(page.rows);
                    self.terminal.insert_with_banner(
                        &banner,
                        &after,
                        size,
                        self.theme.background(),
                    )?;
                    self.banner_committed = !banner.is_empty();
                } else {
                    self.terminal.clear_top()?;
                    self.terminal
                        .insert_with_bg(&page.rows, self.theme.background())?;
                }
                self.note_output(true, self.focused);
            }
            self.renderer.mark_committed(&page.ids);
            self.renderer.mark_committed_runs(&page.runs);
            self.emitted = active;
        }

        let plan = self.renderer.plan_inline(
            &self.state.blocks(),
            &transcript::subagents(&self.state.tasks, self.state.active_session()),
            !can_commit || holds_commits(&self.state, self.emitted.as_deref()),
            now,
            width,
            tail_budget,
        );
        if !plan.commit.is_empty() || !plan.stream_commit.is_empty() {
            let committed = transcript::commit_lines(&plan);
            if !committed.is_empty() {
                if !self.banner_committed && !self.state.home_visible() {
                    let banner = self.welcome_banner(width, above.max(1));
                    let mut after = Vec::with_capacity(committed.len() + 1);
                    if !banner.is_empty() {
                        after.push(Line::default());
                    }
                    after.extend(committed);
                    self.terminal.insert_with_banner(
                        &banner,
                        &after,
                        size,
                        self.theme.background(),
                    )?;
                    self.banner_committed = !banner.is_empty();
                } else {
                    self.terminal.clear_top()?;
                    self.terminal
                        .insert_with_bg(&committed, self.theme.background())?;
                }
                self.note_output(true, self.focused);
            }
            self.renderer.mark_committed(&plan.commit_ids());
            self.renderer.mark_committed_runs(&plan.commit_runs);
            self.renderer.mark_streamed(&plan.stream_advances);
        }
        if self.focused {
            self.note_output(false, true);
        }

        let mut tail_lines = transcript::tail_lines(&plan);
        let mut painted_top = false;
        let mut tail_from_top = false;
        if self.state.home_visible() {
            self.terminal.clear_top()?;
            self.banner_visible = false;
        } else if !self.banner_committed {
            let welcome = self.welcome_banner(width, above.max(1));
            if !welcome.is_empty()
                && self.terminal.inserted() == 0
                && above >= u16::try_from(welcome.len()).unwrap_or(u16::MAX)
            {
                self.terminal
                    .paint_top(&welcome, size, self.theme.background())?;
                painted_top = true;
            } else if tail_lines.is_empty() && !welcome.is_empty() {
                tail_lines = welcome;
                tail_from_top = true;
            }
            self.banner_visible = painted_top || tail_from_top;
            if !painted_top {
                self.terminal.clear_top()?;
            }
        } else {
            let banner = self.welcome_banner(width, above.max(1));
            self.banner_visible =
                self.terminal
                    .repaint_committed_banner(&banner, size, self.theme.background())?;
        }
        let mut screen = self.screen(tail_lines, width, inline, &panel);
        screen.tail_from_top = tail_from_top;
        if self.state.home_visible() {
            screen.tail = self.home_tail(&screen, Rect::new(0, 0, width, inline));
            screen.tail_from_top = true;
        }
        let theme = self.theme;
        self.terminal
            .terminal_mut()
            .draw(|frame| render_screen(frame, &screen, theme))?;
        Ok(())
    }

    /// The screen for a view `height` rows tall: a request in the composer
    /// may use all of it but the box's frame, the status and two transcript
    /// rows.
    fn screen(
        &self,
        tail: Vec<Line<'static>>,
        width: u16,
        height: u16,
        panel: &agents::AgentPanel,
    ) -> Screen {
        let now = self.state.connection.now();
        let pending_requests = pending(&self.state);
        let interrupt = self.keymap.interrupt.label();
        let live = agents::working(&self.state, now, &interrupt, width, self.theme);
        let agent_index = self.view.active_agent_index(&self.state, panel);
        let agents = agents::panel_lines(
            panel,
            agent_index,
            agent_index.map(|_| self.view.agent_scroll),
            now,
            width,
            self.theme,
        );
        let scope = self.state.request_scope();
        let requested = self.state.requests.form_in(&scope).is_some();
        let pending = self.state.pending_prompts();
        let pending_rows = u16::try_from(pending.len()).unwrap_or(3).min(3);
        let rows = dialog_height(width, height, live.is_some(), agents.len(), pending_rows);
        let filter = self.dialog_filter();
        let (head_rows, tail_rows) = dialog_chrome(rows, filter.is_some(), true);
        let overlay = self.overlay(width, rows.saturating_sub(head_rows + tail_rows));
        // Every dialog opens in the composer box, titled on its top edge.
        let (prompt, rule) = match &overlay {
            Some(view) => (
                dialog_contents(view, filter, rows, self.theme),
                layout::titled_rule(&view.title, width, self.theme),
            ),
            None => (
                composer_contents_focused(
                    &self.state,
                    width,
                    rows,
                    self.theme,
                    agent_index.is_none(),
                    self.caret.0,
                ),
                composer::delivery_rule(
                    &self.state,
                    width,
                    self.theme,
                    !requested
                        && self.state.overlays.is_empty()
                        && !self.history_view
                        && self.view.popup.is_none()
                        && agent_index.is_none(),
                ),
            ),
        };
        let view = layout::viewport_with_pending(
            Rect::new(0, 0, width, height),
            u16::try_from(prompt.len()).unwrap_or(1),
            0,
            live.is_some(),
            u16::try_from(agents.len()).unwrap_or(0),
            pending_rows,
        );
        let popup = self
            .view
            .popup
            .as_ref()
            .filter(|_| !requested && overlay.is_none())
            .map(|popup| {
                composer::popup_lines_in(popup, width, usize::from(view.rule.y), self.theme)
            })
            .unwrap_or_default();
        let pending_height = view.pending.height;
        Screen {
            breadcrumb: self.breadcrumb(width),
            tail,
            tail_from_top: false,
            todos: crate::todo::lines(&self.state, now, width, self.theme),
            request: Vec::new(),
            popup,
            live,
            pending: composer::pending_lines(&pending, width, pending_height, now, self.theme),
            agents,
            rule: Some(rule),
            retry: self.retry_line(width),
            notice: self.state.displayed_notice().and_then(|notice| {
                layout::border_notice(notice, width.saturating_sub(4), self.theme)
            }),
            prompt,
            status: self.status_line(pending_requests, width, panel),
        }
    }

    /// The home's rows for the tail the composer leaves free in `area`.
    fn home_tail(&self, screen: &Screen, area: Rect) -> Vec<Line<'static>> {
        let view = layout::viewport_with_pending(
            area,
            u16::try_from(screen.prompt.len()).unwrap_or(1),
            u16::try_from(screen.request.len()).unwrap_or(0),
            screen.live.is_some(),
            u16::try_from(screen.agents.len()).unwrap_or(0),
            u16::try_from(screen.pending.len()).unwrap_or(0),
        );
        let height = view
            .tail
            .height
            .saturating_sub(u16::from(screen.breadcrumb.is_some()));
        crate::home::lines(
            &self.state,
            wiring::VERSION
                .split_once('+')
                .map_or(wiring::VERSION, |(version, _)| version),
            area.width,
            height,
            self.theme,
        )
    }

    fn retry_line(&self, width: u16) -> Option<Line<'static>> {
        let notice = self.state.retry_notice()?;
        layout::border_notice(notice, width.saturating_sub(4) / 2, self.theme)
    }

    /// The filter typed into the top filterable list dialog.
    fn dialog_filter(&self) -> Option<&str> {
        let surface = self.state.overlays.top_surface()?;
        surface.kind().filterable().then(|| surface.filter())
    }

    fn overlay(&self, width: u16, rows: usize) -> Option<OverlayView> {
        overlays::view_in(
            &self.state,
            self.state.connection.now(),
            width.saturating_sub(layout::COMPOSER_INSET),
            rows,
            self.theme,
        )
    }

    fn breadcrumb(&self, width: u16) -> Option<Line<'static>> {
        if self.view.trail.is_empty() {
            return None;
        }
        let active = self.state.active_session()?;
        let mut parts: Vec<String> = self
            .view
            .trail
            .parents()
            .iter()
            .map(|session_id| self.session_label(session_id))
            .collect();
        parts.push(self.session_label(active));
        let text = format!(
            "{}   esc back",
            parts.join(&format!(" {} ", self.theme.arrow()))
        );
        Some(transcript::omitted_line(&text, width, self.theme))
    }

    fn session_label(&self, session_id: &str) -> String {
        self.state
            .sessions
            .get(session_id)
            .and_then(|summary| summary.title.clone())
            .unwrap_or_else(|| session_id.to_string())
    }

    fn status_line(
        &self,
        pending_requests: u32,
        width: u16,
        panel: &agents::AgentPanel,
    ) -> Line<'static> {
        let footer = self.state.footer();
        let connection = Some(self.state.connection.status());
        let input = StatusInput {
            model: footer.model.as_deref(),
            no_model: footer.no_model,
            context: Some(footer.context),
            cost: footer.cost,
            directory: footer.directory.as_deref(),
            branch: footer.branch.as_deref(),
            goal: footer.goal.as_ref(),
            waiting: pending_requests,
            questions: u32::try_from(self.state.requests.posted().count()).unwrap_or(u32::MAX),
            subagents: panel.running_subs(),
            bg_shells: panel.running_shells(),
            connection,
            attention: self.attention,
            focused: self.focused,
            expanded: self.renderer.expand_all(),
            system_stats: footer.system_stats,
        };
        layout::status_line(&input, width, self.theme)
    }

    fn ring_bell(&self) {
        let mut stdout = io::stdout();
        let _ = stdout.write_all(b"\x07");
        let _ = stdout.flush();
    }

    fn write_title(&self, needs_input: bool) {
        if !self.terminal_title {
            return;
        }
        let title = if needs_input {
            "\x1b]0;plasma · input needed\x07"
        } else {
            "\x1b]0;plasma\x07"
        };
        let mut stdout = io::stdout();
        let _ = stdout.write_all(title.as_bytes());
        let _ = stdout.flush();
    }
}

/// How long a stream message waits for its frame, `since_draw` after the last.
pub fn draw_wait(since_draw: Duration) -> Duration {
    DRAW_GAP.saturating_sub(since_draw)
}

/// How long the loop sleeps before the next tick (local terminal).
pub fn tick_period(redraws: bool) -> Duration {
    tick_period_for(redraws, false)
}

/// How long the loop sleeps before the next tick, throttled over SSH/mosh.
pub fn tick_period_for(redraws: bool, remote: bool) -> Duration {
    if !redraws {
        IDLE_TICK
    } else if remote {
        REMOTE_TICK
    } else {
        TICK
    }
}

/// Cadence for welcome orb frames, throttled over SSH/mosh.
pub fn welcome_tick_for(remote: bool) -> Duration {
    if remote {
        REMOTE_WELCOME_TICK
    } else {
        WELCOME_TICK
    }
}

/// Whether the editor's cursor sits on the last logical line of the draft.
fn editor_at_last_line(editor: &plasma_tui_core::Editor) -> bool {
    !editor
        .text()
        .chars()
        .skip(editor.cursor())
        .any(|ch| ch == '\n')
}

fn tail_height_after_todos(avail_tail: u16, todo_lines: usize) -> usize {
    let todo_take = if todo_lines == 0 || avail_tail <= 2 {
        0
    } else {
        let r = u16::try_from(todo_lines)
            .unwrap_or(u16::MAX)
            .min(avail_tail.saturating_sub(1));
        r + u16::from(avail_tail > r + 1)
    };
    usize::from(avail_tail.saturating_sub(todo_take))
}

/// Whether pressing `Down` from the composer should focus the agents panel.
fn down_reaches_agents(state: &AppState, panel: &agents::AgentPanel) -> bool {
    panel.agents.len() > 1
        && editor_at_last_line(state.composer.editor())
        && !state.composer.editor().browsing_history()
}

/// Which row in the agents panel `Down` from the composer should focus:
/// the first child when `main` is row 0 and already open, else row 0.
fn initial_agent_focus(panel: &agents::AgentPanel) -> Option<usize> {
    if panel.agents.len() <= 1 {
        return None;
    }
    if panel.agents[0].current {
        Some(1)
    } else {
        Some(0)
    }
}

/// Handle a prepared bracketed paste while an overlay is open.
///
/// Ignores action/read-only overlays, appends directly to text fields in
/// `Overlay::Form`, and emits one capped `Msg::OverlayFilter` on filterable
/// pickers.
fn paste_into_overlay(state: &mut AppState, text: &str) -> Option<Msg> {
    let single: String = text.chars().filter(|&c| c != '\n' && c != '\r').collect();
    if single.is_empty() {
        return None;
    }
    match state.overlays.top() {
        Some(
            Overlay::Mcp | Overlay::Import | Overlay::Questions | Overlay::Goal | Overlay::Settings,
        )
        | None => None,
        Some(Overlay::Form) => {
            let row = state
                .overlays
                .top_surface()
                .map_or(0, plasma_tui_core::Surface::selected);
            if let Some(form) = state.manage.form.as_mut()
                && let Some(&idx) = form.visible().get(row)
            {
                let field = &mut form.fields[idx];
                if field.choices.is_empty() && !field.locked {
                    field.value.push_str(&single);
                    form.error = None;
                }
            }
            None
        }
        Some(_) => {
            let current = state
                .overlays
                .top_surface()
                .map_or("", plasma_tui_core::Surface::filter);
            let filter: String = current
                .chars()
                .chain(single.chars())
                .take(MAX_OVERLAY_FILTER_CHARS)
                .collect();
            Some(Msg::OverlayFilter { filter })
        }
    }
}

/// Whether a timer tick must repaint: only a moving clock (a running turn, a
/// running agent or a pending request) is worth a frame.
/// An idle, connected client renders nothing between inputs.
pub fn tick_redraws(state: &AppState) -> bool {
    let running = state
        .active_session()
        .is_some_and(|session_id| state.sessions.is_running(session_id));
    let waiting = state
        .active_session()
        .is_some_and(|session_id| state.requests.pending_for(session_id) > 0);
    let agents = agents::panel(state).running() > 0;
    let active_todo = state
        .active_todos()
        .iter()
        .any(|item| item.status == plasma_tui_core::TodoStatus::InProgress);
    let live_tools = state
        .blocks()
        .iter()
        .any(|block| matches!(&block.kind, BlockKind::ToolRun(run) if run.live));
    let session_tree_running = state.overlays.top() == Some(Overlay::Sessions)
        && state
            .sessions
            .summaries()
            .iter()
            .any(|s| state.sessions.is_running(&s.id));
    let submitting = state.pending_prompts().iter().any(|item| {
        matches!(
            item.phase,
            plasma_tui_core::prompt::PendingPhase::Submitting
                | plasma_tui_core::prompt::PendingPhase::Preparing
        )
    });
    state.connection.is_connected()
        && (state.home_live()
            || running
            || waiting
            || agents
            || active_todo
            || live_tools
            || session_tree_running
            || submitting
            || state.starting_turn().is_some())
}

fn fullscreen_banner_rows(state: &AppState, width: u16, height: usize, theme: Theme) -> usize {
    if state.home_visible() {
        return 0;
    }
    crate::home::welcome_lines_in(
        state,
        wiring::VERSION
            .split_once('+')
            .map_or(wiring::VERSION, |(v, _)| v),
        0.0,
        width,
        u16::try_from(height).unwrap_or(u16::MAX),
        theme,
    )
    .len()
}

/// Expand or collapse `fold` in the fullscreen view and keep the rows above
/// it where they were.
pub fn toggle_fold(
    renderer: &mut Renderer,
    state: &mut AppState,
    fold: Fold,
    now: f64,
    width: u16,
    height: usize,
    theme: Theme,
) {
    refold_with_banner(renderer, state, now, width, height, theme, 0, |renderer| {
        renderer.toggle(fold);
    });
}

/// Expand every tool call in the fullscreen view, or fold them back, keeping
/// the rows above where they were.
pub fn toggle_expand_all(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
    theme: Theme,
) {
    refold_with_banner(renderer, state, now, width, height, theme, 0, |renderer| {
        renderer.set_expand_all(!renderer.expand_all());
    });
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal refold helper threads screen geometry and banner state"
)]
fn refold_with_banner(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
    _theme: Theme,
    banner_rows: usize,
    apply: impl FnOnce(&mut Renderer),
) {
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let items = transcript::sequence(&blocks, &subagents);
    let before = renderer.measure(&items, now, width);
    apply(renderer);
    let after = renderer.measure(&items, now, width);
    let banner_gap = usize::from(banner_rows > 0 && after > 0);
    let head = banner_rows + banner_gap;
    let following = state.scroll.following();
    // A scrolled view already keeps its top row when the transcript grows.
    state.scroll.measure(head + after, height);
    let delta = isize::try_from(after).unwrap_or(isize::MAX)
        - isize::try_from(before).unwrap_or(isize::MAX);
    if (following && delta > 0) || delta < 0 {
        state.scroll.scroll(-delta);
    }
}

/// Rows one page key scrolls: the view less two rows of overlap.
fn page(rows: usize) -> isize {
    isize::try_from(rows.saturating_sub(2).max(1)).unwrap_or(isize::MAX)
}

/// Whether this draw may commit nothing to scrollback.
///
/// Only a request the view shows and can answer, one owned by the active
/// session, holds the transcript. Until the active session's page is written
/// (`emitted`), nothing of it commits either: the page write would otherwise
/// repeat a block committed before the first load.
pub fn holds_commits(state: &AppState, emitted: Option<&str>) -> bool {
    let Some(active) = state.active_session() else {
        return false;
    };
    emitted != Some(active) || state.requests.pending_for(active) > 0
}

fn pending(state: &AppState) -> u32 {
    u32::try_from(state.requests.forms().len() - state.requests.posted().count())
        .unwrap_or(u32::MAX)
}

/// Clears `k`'s rerun mark and reports whether it was set; drops `k` when not.
fn rerun(inflight: &Mutex<HashMap<String, bool>>, k: &str) -> bool {
    let mut busy = inflight.lock().unwrap_or_else(PoisonError::into_inner);
    if busy.get(k) == Some(&true) {
        busy.insert(k.to_owned(), false);
        return true;
    }
    busy.remove(k);
    false
}

/// The single worker for ordered effects.
fn spawn_ordered(
    client: Arc<Client>,
    tx: UnboundedSender<Msg>,
) -> UnboundedSender<(Effect, Option<LocationQuery>)> {
    let (ordered_tx, mut ordered) =
        tokio::sync::mpsc::unbounded_channel::<(Effect, Option<LocationQuery>)>();
    tokio::spawn(async move {
        while let Some((effect, location)) = ordered.recv().await {
            if tx.is_closed() {
                break;
            }
            let msg = wiring::execute(&client, location.as_ref(), effect).await;
            if tx.send(msg).is_err() {
                break;
            }
        }
    });
    ordered_tx
}

fn spawn_input(
    tx: UnboundedSender<Input>,
    stop: Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        while !tx.is_closed() && !stop.load(std::sync::atomic::Ordering::Acquire) {
            if terminal::io_waiting() {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let ready = {
                // Keep terminal query replies out of both poll and read.
                // 50ms poll timeout (~20 Hz idle) wakes immediately on input.
                let _guard = terminal::lock_io();
                match event::poll(Duration::from_millis(50)) {
                    Ok(true) => Some(event::read()),
                    Ok(false) => None,
                    Err(_) => break,
                }
            };
            let Some(ready) = ready else {
                continue;
            };
            match ready {
                Ok(event::Event::Key(key)) => {
                    if tx.send(Input::Key(key)).is_err() {
                        break;
                    }
                }
                Ok(event::Event::Paste(text)) => {
                    if tx.send(Input::Paste(text)).is_err() {
                        break;
                    }
                }
                Ok(event::Event::Resize(_, _)) => {
                    if tx.send(Input::Resize).is_err() {
                        break;
                    }
                }
                Ok(event::Event::FocusGained) => {
                    if tx.send(Input::Focus(true)).is_err() {
                        break;
                    }
                }
                Ok(event::Event::FocusLost) => {
                    if tx.send(Input::Focus(false)).is_err() {
                        break;
                    }
                }
                Ok(event::Event::Mouse(_)) => {}
                Err(_) => break,
            }
        }
    })
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as f64)
        .unwrap_or(0.0)
}

/// The theme with the colour tier `/theme` stored; `auto` keeps detection.
fn themed(theme: Theme, settings: &plasma_tui_core::Settings) -> Theme {
    let detected = Theme::detect(terminal::environment);
    let color = match settings.theme_name() {
        "auto" => detected.color_tier(),
        name => crate::theme::ColorTier::parse(name).unwrap_or(detected.color_tier()),
    };
    theme.with_color_tier(color)
}

#[cfg(test)]
mod runtime_tests {
    use super::*;
    use plasma_protocol::TaskStatus;

    #[test]
    fn history_prepend_keeps_rows_anchored_without_reemitting_inline_history()
    -> Result<(), Box<dyn std::error::Error>> {
        use plasma_tui_core::transcript::{MessageKind, TranscriptMessage};
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "s1".into(),
            },
        );
        let message = |i: usize| TranscriptMessage {
            id: format!("m{i}"),
            created: i as f64,
            kind: MessageKind::User {
                text: format!("message {i}"),
            },
            local: false,
            revision: 0,
        };
        state
            .transcript
            .replace_messages("s1", (10..30).map(message).collect(), Some("m10"), 0);
        let theme = Theme::new(
            crate::theme::ColorTier::Mono,
            crate::theme::GlyphTier::Ascii,
        );
        let mut renderer = Renderer::new(theme);
        let page = state.emission().ok_or("missing emission page")?;
        renderer.mark_committed(
            &page
                .blocks
                .iter()
                .map(|block| block.id.clone())
                .collect::<Vec<_>>(),
        );
        let _ = fullscreen_tail(&mut renderer, &mut state, 100.0, 80, 8, theme);
        update(&mut state, Msg::ScrollTranscript { delta: -1000 });
        let before = fullscreen_tail(&mut renderer, &mut state, 100.0, 80, 8, theme).lines;
        update(&mut state, Msg::LoadOlder);
        state
            .transcript
            .prepend_messages("s1", (0..10).map(message).collect(), None);
        state.history_prepended = true;
        let ids = state
            .blocks()
            .iter()
            .filter(|block| (0..10).any(|i| block.id.message_id == format!("m{i}")))
            .map(|block| block.id.clone())
            .collect::<Vec<_>>();
        renderer.mark_committed(&ids);
        let after = fullscreen_tail(&mut renderer, &mut state, 100.0, 80, 8, theme).lines;
        assert_eq!(&before[2..], &after[2..]);
        let blocks = state.blocks();
        let plan = renderer.plan(&blocks, &[], false, 100.0, 80);
        assert!(plan.commit.is_empty());
        assert!(plan.tail.is_empty());
        Ok(())
    }

    #[test]
    fn focused_agent_hotkeys_do_not_steal_typed_letters() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        state
            .tasks
            .apply_task(&agent_task("scout", TaskStatus::Running, 1.0)?);
        let mut view = View::default();
        view.focus_agent(&agents::panel(&state), Some(0), state.composer.revision());
        assert!(
            view.key_context(&state).agents,
            "empty draft keeps the agent hotkeys"
        );
        state.composer.editor_mut().insert_char('p');
        let context = view.key_context(&state);
        assert!(!context.agents);
        let key = KeyEvent::new(event::KeyCode::Char('x'), event::KeyModifiers::NONE);
        assert_eq!(
            KeyState::default().dispatch(key, &KeyMap::default(), &context),
            Some(Action::Insert('x'))
        );
        Ok(())
    }

    #[test]
    fn agent_focus_follows_the_same_session_when_a_sibling_finishes()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        for (idx, id) in ["left", "target", "right"].into_iter().enumerate() {
            state
                .tasks
                .apply_task(&agent_task(id, TaskStatus::Running, idx as f64)?);
        }
        let mut view = View::default();
        view.focus_agent(&agents::panel(&state), Some(2), state.composer.revision());

        state
            .tasks
            .apply_task(&agent_task("left", TaskStatus::Completed, 4.0)?);
        let panel = agents::panel(&state);
        assert_eq!(view.agent_index(&panel), Some(1));
        assert_eq!(view.focused_agent_session(&panel), Some("target"));

        state
            .tasks
            .apply_task(&agent_task("target", TaskStatus::Completed, 5.0)?);
        let panel = agents::panel(&state);
        assert_eq!(view.agent_index(&panel), None);
        assert_eq!(view.focused_agent_session(&panel), None);
        Ok(())
    }

    #[test]
    fn tasks_picker_keeps_the_selected_session_when_a_task_update_reorders_rows()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        state
            .tasks
            .apply_task(&agent_task("target", TaskStatus::Running, 1.0)?);
        state
            .tasks
            .apply_task(&agent_task("other", TaskStatus::Running, 2.0)?);
        state.overlays.push(Overlay::Agents);
        let surface = state
            .overlays
            .top_surface_mut()
            .ok_or("missing Tasks picker")?;
        surface.move_selection(1, 2);

        update_preserving_agent_selection(
            &mut state,
            Msg::TasksLoaded {
                session_id: "parent".into(),
                tasks: vec![agent_task("target", TaskStatus::Completed, 3.0)?],
            },
        );
        let surface = state
            .overlays
            .top_surface()
            .ok_or("missing Tasks picker after refresh")?;
        assert_eq!(surface.selected(), 0);
        assert_eq!(surface_rows(&state, surface).items()[0].id, "target");
        Ok(())
    }

    #[test]
    fn tasks_picker_enter_never_opens_a_replacement() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        let other = agent_task("other", TaskStatus::Running, 1.0)?;
        state.tasks.apply_task(&other);
        state
            .tasks
            .apply_task(&agent_task("target", TaskStatus::Running, 2.0)?);
        state.overlays.push(Overlay::Agents);
        let surface = state.overlays.top_surface().ok_or("missing Tasks picker")?;
        assert_eq!(
            surface_rows(&state, surface).items()[surface.selected()].id,
            "target"
        );

        for _ in 0..2 {
            update_preserving_agent_selection(
                &mut state,
                Msg::TasksLoaded {
                    session_id: "parent".into(),
                    tasks: vec![other.clone()],
                },
            );
        }

        assert_eq!(transcript::newest_child(&state).as_deref(), Some("other"));
        let view = View::default();
        let enter = enter_action(&state, &view)?;
        assert_eq!(enter, Action::OverlayAccept);
        assert_eq!(view.agent_open_target(&state, &enter), Some(None));

        let theme = Theme::new(
            crate::theme::ColorTier::Mono,
            crate::theme::GlyphTier::Ascii,
        );
        let picker = overlays::view(&state, 3.0, 80, theme).ok_or("missing Tasks picker render")?;
        let row = &picker.lines[0];
        assert!(row.spans.iter().any(|span| span.content.contains("other")));
        assert_eq!(row.spans[0].content, overlays::marker(false, theme));
        assert_eq!(
            view.agent_open_target(&state, &enter_action(&state, &view)?),
            Some(None)
        );

        update(&mut state, Msg::OverlayMove { delta: 1 });
        assert_eq!(
            view.agent_open_target(&state, &enter_action(&state, &view)?),
            Some(Some("other".into()))
        );
        Ok(())
    }

    #[test]
    fn agent_enter_falls_back_only_without_a_focused_identity()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        state
            .tasks
            .apply_task(&agent_task("other", TaskStatus::Running, 1.0)?);
        state
            .tasks
            .apply_task(&agent_task("target", TaskStatus::Running, 2.0)?);
        let mut task_only = agent_task("task-only", TaskStatus::Running, 3.0)?;
        task_only.session_id = None;
        state.tasks.apply_task(&task_only);
        let mut view = View::default();
        let enter = enter_action(&state, &view)?;
        assert_eq!(enter, Action::OpenChild);
        assert_eq!(
            view.agent_open_target(&state, &enter),
            Some(Some("target".into()))
        );

        let theme = Theme::new(
            crate::theme::ColorTier::Mono,
            crate::theme::GlyphTier::Ascii,
        );
        let panel = agents::panel(&state);
        view.focus_agent(&panel, Some(1), state.composer.revision());
        assert_eq!(
            view.agent_open_target(&state, &enter),
            Some(Some("other".into()))
        );

        view.focus_agent(&panel, Some(3), state.composer.revision());
        assert!(matches!(&view.agent_focus, Some(AgentFocus::Task(id)) if id == &task_only.id));
        assert_eq!(view.agent_index(&panel), Some(3));
        assert_eq!(view.agent_open_target(&state, &enter), Some(None));
        let lines = agents::panel_lines(&panel, view.agent_index(&panel), None, 3.0, 80, theme);
        assert!(
            !lines
                .iter()
                .flat_map(|line| &line.spans)
                .any(|span| span.content.contains("enter open"))
        );

        // Make the fallback a different child from the disappearing session.
        let mut waiting = agent_task("other", TaskStatus::Running, 1.0)?;
        waiting.status = TaskStatus::Waiting;
        waiting.time.updated = 4.0;
        state.tasks.apply_task(&waiting);

        for (idx, task) in [
            (3, task_only),
            (2, agent_task("target", TaskStatus::Running, 2.0)?),
        ] {
            view.focus_agent(&agents::panel(&state), Some(idx), state.composer.revision());
            assert_eq!(view.agent_index(&agents::panel(&state)), Some(idx));
            let mut completed = task;
            completed.status = TaskStatus::Completed;
            completed.time.updated = 4.0;
            state.tasks.apply_task(&completed);

            assert_eq!(transcript::newest_child(&state).as_deref(), Some("other"));
            assert_eq!(
                view.agent_open_target(&state, &enter_action(&state, &view)?),
                Some(None)
            );

            let panel = agents::panel(&state);
            let index = view.agent_index(&panel);
            assert_eq!(index, None);
            assert!(!agents::panel_lines(&panel, index, None, 4.0, 80, theme).is_empty());
            assert_eq!(
                view.agent_open_target(&state, &enter_action(&state, &view)?),
                Some(None)
            );
        }
        Ok(())
    }

    fn enter_action(state: &AppState, view: &View) -> Result<Action, &'static str> {
        use ratatui::crossterm::event::{KeyCode, KeyModifiers};
        KeyState::default()
            .dispatch(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                &KeyMap::default(),
                &view.key_context(state),
            )
            .ok_or("Enter did not dispatch an action")
    }

    fn agent_task(
        id: &str,
        status: TaskStatus,
        updated: f64,
    ) -> Result<plasma_protocol::TaskInfo, serde_json::Error> {
        let mut task: plasma_protocol::TaskInfo = serde_json::from_value(serde_json::json!({
            "id": format!("task_{id}"), "parentID": "parent", "sessionID": id,
            "title": id, "status": "running", "dependencies": [], "background": false,
            "time": { "created": updated, "updated": updated }
        }))?;
        task.status = status;
        Ok(task)
    }

    #[test]
    fn take_queued_batches_up_to_cap_and_leaves_remaining_items()
    -> Result<(), Box<dyn std::error::Error>> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        for i in 0..80usize {
            tx.send(i)?;
        }
        let first = rx.try_recv()?;
        let mut drained = vec![first];
        let mut remaining = MAX_COALESCE_EXTRA;
        while let Some(item) = take_queued(&mut rx, &mut remaining) {
            drained.push(item);
        }
        assert_eq!(remaining, 0);
        assert_eq!(drained.len(), MAX_COALESCE_EXTRA + 1);
        assert_eq!(drained[0], 0);
        assert_eq!(drained[MAX_COALESCE_EXTRA], MAX_COALESCE_EXTRA);

        // Remaining 16 items stay queued for the next iteration; draining empties cleanly.
        let mut remaining = MAX_COALESCE_EXTRA;
        let mut second_batch = Vec::new();
        while let Some(item) = take_queued(&mut rx, &mut remaining) {
            second_batch.push(item);
        }
        assert_eq!(second_batch.len(), 16);
        assert_eq!(second_batch[0], 64);
        assert_eq!(second_batch[15], 79);
        assert_eq!(remaining, MAX_COALESCE_EXTRA - 16);
        assert!(take_queued(&mut rx, &mut remaining).is_none());
        Ok(())
    }

    #[test]
    fn interactive_input_excludes_resize() {
        assert!(is_interactive_input(&Input::Key(KeyEvent::new(
            event::KeyCode::Char('a'),
            event::KeyModifiers::NONE
        ))));
        assert!(is_interactive_input(&Input::Paste("hi".to_owned())));
        assert!(!is_interactive_input(&Input::Resize));
        assert!(is_interactive_input(&Input::Focus(true)));

        assert!(!is_user_action(&Input::Resize));
        assert!(!is_user_action(&Input::Focus(false)));
        assert!(!is_user_action(&Input::Focus(true)));
        assert!(is_user_action(&Input::Paste("hi".to_owned())));
        assert!(is_user_action(&Input::Key(KeyEvent::new(
            event::KeyCode::Char('a'),
            event::KeyModifiers::NONE
        ))));
    }

    #[test]
    fn ssh_cadences_throttle_live_and_welcome_ticks() {
        assert_eq!(tick_period_for(true, false), TICK);
        assert_eq!(tick_period_for(true, true), REMOTE_TICK);
        assert_eq!(tick_period_for(false, true), IDLE_TICK);
        assert_eq!(welcome_tick_for(false), WELCOME_TICK);
        assert_eq!(welcome_tick_for(true), REMOTE_WELCOME_TICK);
        assert!(REMOTE_TICK > TICK);
        assert!(REMOTE_WELCOME_TICK > WELCOME_TICK);
    }

    #[test]
    fn paste_into_overlay_ignores_action_overlays_appends_form_text_and_caps_filter()
    -> Result<(), Box<dyn std::error::Error>> {
        // Action/read-only overlays ignore bracketed pastes.
        for overlay in [
            Overlay::Mcp,
            Overlay::Import,
            Overlay::Questions,
            Overlay::Goal,
            Overlay::Settings,
        ] {
            let mut state = AppState::default();
            state.overlays.push(overlay);
            assert!(
                paste_into_overlay(&mut state, "ignored paste").is_none(),
                "{overlay:?} must ignore paste"
            );
        }

        // Overlay::Form appends single-line text directly to unlocked text fields and ignores choice fields.
        let mut state = AppState::default();
        state.composer.set_draft("/connect custom");
        update(&mut state, Msg::SubmitPrompt);
        assert_eq!(state.overlays.top(), Some(Overlay::Form));
        // Field 0 is Provider ID (unlocked text field).
        assert!(paste_into_overlay(&mut state, "my-\nprovider\r").is_none());
        let form = state.manage.form.as_ref().ok_or("missing custom form")?;
        assert_eq!(form.fields[0].value, "my-provider");

        // Filterable pickers emit ONE capped Msg::OverlayFilter.
        let mut state = AppState::default();
        state.overlays.push(Overlay::Sessions);
        let huge = "a\n".repeat(300);
        let msg = paste_into_overlay(&mut state, &huge).ok_or("expected filter msg")?;
        let Msg::OverlayFilter { filter } = msg else {
            return Err(format!("expected OverlayFilter, got {msg:?}").into());
        };
        assert_eq!(filter.chars().count(), MAX_OVERLAY_FILTER_CHARS);
        assert!(!filter.contains('\n'));
        Ok(())
    }

    #[test]
    fn agent_navigation_scrolls_statefully_and_exits_to_composer_on_up_at_zero()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        for i in 0..12usize {
            state.tasks.apply_task(&agent_task(
                &format!("kid_{i}"),
                TaskStatus::Running,
                i as f64,
            )?);
        }
        let panel = agents::panel(&state);
        assert!(panel.agents[0].current);
        assert_eq!(
            initial_agent_focus(&panel),
            Some(1),
            "when main is row 0 and current, Down focuses first child"
        );

        let room = usize::from(layout::AGENT_ROWS) - 2;
        let mut view = View::default();
        let rev = state.composer.revision();
        view.focus_agent(&panel, Some(1), rev);
        assert_eq!(view.agent_scroll, 0);

        // Moving down past the visible window advances scroll minimally.
        view.focus_agent(&panel, Some(room + 1), rev);
        let after_down = view.agent_scroll;
        assert_eq!(
            after_down,
            2,
            "scroll must advance minimally to keep row {} visible",
            room + 1
        );

        // Moving up by 1 within the visible window keeps scroll steady (no snap-back).
        view.focus_agent(&panel, Some(room), rev);
        assert_eq!(view.agent_scroll, after_down);

        // Moving back to row 0 pulls scroll to 0, and stepping above 0 releases focus to composer.
        view.focus_agent(&panel, Some(0), rev);
        assert_eq!(view.agent_scroll, 0);
        assert_eq!(view.agent_index(&panel), Some(0));
        view.focus_agent(&panel, None, rev);
        assert_eq!(view.agent_index(&panel), None);
        Ok(())
    }

    #[test]
    fn trail_enter_deduplicates_and_unwinds_existing_sessions() {
        let mut trail = Trail::default();

        // Opening the currently shown session adds nothing.
        trail.enter(Some("ses_a"), "ses_a");
        assert!(trail.is_empty());

        // Drilling down builds a clean breadcrumb chain: A -> B -> C.
        trail.enter(Some("ses_a"), "ses_b");
        assert_eq!(trail.parents(), ["ses_a"]);
        trail.enter(Some("ses_b"), "ses_c");
        assert_eq!(trail.parents(), ["ses_a", "ses_b"]);

        // Navigating back to an earlier session unwinds instead of appending duplicates.
        trail.enter(Some("ses_c"), "ses_b");
        assert_eq!(trail.parents(), ["ses_a"]);

        // Navigating forward to a new session from B keeps A > B > D.
        trail.enter(Some("ses_b"), "ses_d");
        assert_eq!(trail.parents(), ["ses_a", "ses_b"]);

        // Jumping all the way back to root A clears the trail cleanly.
        trail.enter(Some("ses_d"), "ses_a");
        assert!(trail.is_empty());

        // Repeated hops between A and B never grow the trail past 1 parent.
        for _ in 0..4 {
            trail.enter(Some("ses_a"), "ses_b");
            assert_eq!(trail.parents(), ["ses_a"]);
            trail.enter(Some("ses_b"), "ses_a");
            assert!(trail.is_empty());
        }
    }

    #[test]
    fn escape_in_running_child_interrupts_and_idle_escape_returns_to_parent()
    -> Result<(), Box<dyn std::error::Error>> {
        use plasma_tui_core::SessionStatus;
        use ratatui::crossterm::event::{KeyCode, KeyModifiers};

        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "child".into(),
            },
        );
        state.sessions.set_status("child", SessionStatus::Running);

        let mut view = View::default();
        view.trail.enter(Some("parent"), "child");
        assert_eq!(view.trail.parents(), ["parent"]);

        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let map = KeyMap::default();
        let mut keys = KeyState::default();
        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::Interrupt),
            "Esc inside a running child session must interrupt it"
        );
        assert_eq!(state.active_session(), Some("child"));

        // Right after an interrupt, an immediate accidental double-Esc stays in child.
        view.last_interrupt = Some(Instant::now());
        state.sessions.set_status("child", SessionStatus::Idle);
        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::Back)
        );
        assert_eq!(view.back(&state), BackOutcome::Nothing);
        assert_eq!(view.trail.parents(), ["parent"]);

        // Once idle (no recent interrupt), Esc pops the trail back to the parent.
        view.last_interrupt = None;
        assert_eq!(
            view.back(&state),
            BackOutcome::LeaveChild("parent".into())
        );

        // Switching to an unrelated root via `/sessions` rebuilds an empty trail,
        // while switching directly to a child builds `[root]`.
        let root_a: plasma_protocol::SessionInfo = serde_json::from_value(serde_json::json!({
            "id": "root_a",
            "title": "root a",
            "cost": 0.0,
            "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "location": { "directory": "/tmp" },
            "time": { "created": 1.0, "updated": 1.0 }
        }))?;
        let child_b: plasma_protocol::SessionInfo = serde_json::from_value(serde_json::json!({
            "id": "child_b",
            "parentID": "root_a",
            "title": "child b",
            "cost": 0.0,
            "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "location": { "directory": "/tmp" },
            "time": { "created": 2.0, "updated": 2.0 }
        }))?;
        state.sessions.insert(&root_a);
        state.sessions.insert(&child_b);
        assert!(Trail::for_session(&state, "root_a").is_empty());
        assert_eq!(Trail::for_session(&state, "child_b").parents(), ["root_a"]);
        assert!(view.trail.is_empty());
        Ok(())
    }

    #[test]
    fn each_escape_press_performs_exactly_one_atomic_step() -> Result<(), Box<dyn std::error::Error>>
    {
        use plasma_tui_core::SessionStatus;
        use ratatui::crossterm::event::{KeyCode, KeyModifiers};

        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        state.sessions.set_status("parent", SessionStatus::Running);
        state
            .tasks
            .apply_task(&agent_task("scout", TaskStatus::Running, 1.0)?);
        state.composer.set_draft("/he");

        let mut view = View {
            popup: composer::popup(&state, 0),
            ..View::default()
        };
        assert!(view.popup.is_some());
        let panel = agents::panel(&state);
        view.focus_agent(&panel, Some(1), state.composer.revision());
        state.overlays.push(Overlay::Help);

        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let map = KeyMap::default();
        let mut keys = KeyState::default();

        // 1st Esc: dismisses completion popup only.
        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::PopupDismiss)
        );
        view.popup = None;
        view.popup_dismissed = true;
        assert!(view.active_agent_index(&state, &panel).is_some());
        assert!(!state.overlays.is_empty());
        assert_eq!(state.composer.draft(), "/he");

        // 2nd Esc: leaves focused agents panel only (overlay and draft intact).
        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::Back)
        );
        assert_eq!(view.back(&state), BackOutcome::LeftAgents);
        assert_eq!(view.active_agent_index(&state, &panel), None);
        assert!(!state.overlays.is_empty());
        assert_eq!(state.composer.draft(), "/he");

        // 3rd Esc: closes top overlay only (running session and draft intact).
        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::Back)
        );
        assert_eq!(view.back(&state), BackOutcome::PopOverlay);
        update(&mut state, Msg::PopOverlay);
        assert!(state.overlays.is_empty());
        assert_eq!(state.composer.draft(), "/he");

        // 4th Esc: interrupts the running session.
        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::Interrupt)
        );
        Ok(())
    }

    #[test]
    fn down_reaches_agents_from_non_empty_single_and_multiline_drafts_preserving_draft()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        state
            .tasks
            .apply_task(&agent_task("scout", TaskStatus::Running, 1.0)?);

        // Single-line non-empty draft: Down focuses agents while keeping the draft intact.
        state.composer.set_draft("ship the fix");
        let mut view = View::default();
        assert!(view.step_down_into_agents(&state));
        let panel = agents::panel(&state);
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));
        assert_eq!(state.composer.draft(), "ship the fix");
        assert!(view.key_context(&state).agents);

        // Multi-line draft with cursor on line 1: Down moves to line 2, not agents.
        view.clear_agent_focus();
        state.composer.set_draft("line one\nline two");
        state.composer.editor_mut().set_cursor(4);
        assert!(!view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), None);
        state.composer.editor_mut().move_down_or_history();
        assert_eq!(state.composer.editor().cursor(), 13);

        // Now on line 2 (last line): Down focuses agents and preserves draft + cursor.
        assert!(view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));
        assert_eq!(state.composer.draft(), "line one\nline two");
        assert_eq!(state.composer.editor().cursor(), 13);

        // Browsing prompt history: Down steps forward through history instead of jumping to agents.
        view.clear_agent_focus();
        state.composer.editor_mut().record_history("older prompt");
        state.composer.set_draft("current draft");
        state.composer.editor_mut().move_up_or_history();
        assert_eq!(state.composer.draft(), "older prompt");
        assert!(!view.step_down_into_agents(&state));
        state.composer.editor_mut().move_down_or_history();
        assert_eq!(state.composer.draft(), "current draft");
        assert!(view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));
        assert_eq!(state.composer.draft(), "current draft");
        Ok(())
    }

    #[test]
    fn up_from_row_zero_escape_and_typing_return_to_prompt_preserving_draft()
    -> Result<(), Box<dyn std::error::Error>> {
        use ratatui::crossterm::event::{KeyCode, KeyModifiers};

        let mut state = AppState::default();
        update(
            &mut state,
            Msg::SelectSession {
                session_id: "parent".into(),
            },
        );
        state
            .tasks
            .apply_task(&agent_task("scout", TaskStatus::Running, 1.0)?);
        state.composer.set_draft("hello");

        let panel = agents::panel(&state);
        let mut view = View::default();
        assert!(view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));

        // Up from row 1 -> row 0 (main), draft untouched.
        view.move_agent(&state, -1);
        assert_eq!(view.active_agent_index(&state, &panel), Some(0));
        assert_eq!(state.composer.draft(), "hello");

        // Up from row 0 -> returns focus to prompt, draft untouched.
        view.move_agent(&state, -1);
        assert_eq!(view.active_agent_index(&state, &panel), None);
        assert!(!view.key_context(&state).agents);
        assert_eq!(state.composer.draft(), "hello");

        // Re-focus agents, then Esc returns focus to prompt without clearing draft.
        assert!(view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));
        assert_eq!(view.back(&state), BackOutcome::LeftAgents);
        assert_eq!(view.active_agent_index(&state, &panel), None);
        assert_eq!(state.composer.draft(), "hello");

        // Re-focus agents: x/X trigger stop confirm, Enter opens focused row,
        // and typing a regular char returns focus to prompt and appends to draft.
        assert!(view.step_down_into_agents(&state));
        let map = KeyMap::default();
        let mut keys = KeyState::default();
        let ctx = view.key_context(&state);
        assert!(ctx.agents && !ctx.draft_empty);
        assert_eq!(
            keys.dispatch(
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
                &map,
                &ctx
            ),
            Some(Action::StopAgent)
        );
        assert_eq!(
            keys.dispatch(
                KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT),
                &map,
                &ctx
            ),
            Some(Action::StopAgents)
        );
        let enter = keys
            .dispatch(
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                &map,
                &ctx,
            )
            .ok_or("Enter did not dispatch")?;
        assert_eq!(enter, Action::OpenChild);
        assert_eq!(
            view.agent_open_target(&state, &enter),
            Some(Some("scout".into()))
        );

        let typed = keys.dispatch(
            KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE),
            &map,
            &ctx,
        );
        assert_eq!(typed, Some(Action::Insert('!')));
        state.composer.editor_mut().insert_char('!');
        view.clear_agent_focus();
        assert_eq!(state.composer.draft(), "hello!");
        assert!(!view.key_context(&state).agents);
        assert_eq!(
            keys.dispatch(
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
                &map,
                &view.key_context(&state)
            ),
            Some(Action::Insert('x'))
        );
        Ok(())
    }
}
