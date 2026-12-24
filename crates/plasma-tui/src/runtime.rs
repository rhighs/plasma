use crate::agents;
use crate::composer::{self, Popup};
use crate::keys::{Action, Chord, KeyContext, KeyMap, KeyState};
use crate::layout::{self, StatusInput};
use crate::logging::Logger;
use crate::overlays;
pub use crate::overlays::OverlayView;
pub use crate::screen::{
    FullscreenTail, Screen, composer_contents, dialog_contents, dialog_rows, fullscreen_tail,
    render_screen,
};
use crate::screen::{
    closing_row_fits, composer_contents_with_cursor, dialog_chrome, dialog_height,
    fullscreen_tail_with_banner, popup_area,
};
use crate::select;
use crate::terminal::{self, TerminalSession};
use crate::theme::{ColorTier, TextRole, Theme};
use crate::transcript::{self, Renderer};
use crate::wiring::{self, LaunchArgs};
use plasma_protocol::{Client, EventClient, LocationQuery};
use plasma_tui_core::{
    AppState, BlockId, BlockKind, Effect, Msg, Overlay, PASTE_LIMIT, ScreenMode, prepare_paste,
    surface_rows, update,
};
use ratatui::crossterm::event::{
    self, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::collections::{BTreeSet, HashMap};
use std::io::IsTerminal;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

const TICK: Duration = Duration::from_millis(33);
const REMOTE_TICK: Duration = Duration::from_millis(100);
const DRAW_GAP: Duration = Duration::from_millis(16);
const IDLE_TICK: Duration = Duration::from_millis(250);
const WELCOME_TICK: Duration = Duration::from_millis(66);
const REMOTE_WELCOME_TICK: Duration = Duration::from_millis(250);
const BLINK: Duration = Duration::from_millis(530);
const ORB_AWAKE: Duration = Duration::from_secs(10);
const MAX_OVERLAY_FILTER_CHARS: usize = 256;
const REQUEST_GUARD: Duration = Duration::from_millis(500);
const STATS_POLL: Duration = Duration::from_secs(5);
const MAX_COALESCE_EXTRA: usize = 63;
const WHEEL_ROWS: isize = 3;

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

fn is_user_action(input: &Input) -> bool {
    matches!(
        input,
        Input::Key(_) | Input::Paste(_) | Input::Wheel(..) | Input::Mouse(..)
    )
}

pub fn key_context(state: &AppState, popup: bool) -> KeyContext {
    let active = state.active_session();
    let form = request_head(state).is_some();
    let overlay = !state.overlays.is_empty();
    KeyContext {
        popup: popup && !form && !overlay,
        slash_popup: false,
        overlay,
        sideways: matches!(
            state.overlays.top(),
            Some(Overlay::Settings | Overlay::Form)
        ),
        form: form && !overlay,
        guard: false,
        running: active.is_some_and(|session_id| state.sessions.is_running(session_id)),
        in_child: active.and_then(|id| state.task_parent(id)).is_some(),
        agents: false,
        draft_empty: state.composer.draft().is_empty(),
        shell: state.composer.mode() == plasma_tui_core::Mode::Shell,
        stop_ask: state.stop_ask.is_some(),
        home: !form && !overlay && state.home_navigates(),
        home_selected: !form && state.home_selected().is_some(),
        home_shown: !form
            && state.home_visible()
            && state.composer.draft().is_empty()
            && state.composer.mode() != plasma_tui_core::Mode::Shell,
    }
}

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

#[derive(Debug, Clone, Default)]
pub struct RequestGuard {
    head: Option<String>,
    until: Option<Instant>,
    undrawn: bool,
}

impl RequestGuard {
    pub fn watch(&mut self, head: Option<String>) {
        if head == self.head {
            return;
        }
        self.undrawn = head.is_some();
        self.until = None;
        self.head = head;
    }

    pub fn drawn(&mut self, now: Instant) {
        if self.undrawn {
            self.undrawn = false;
            self.until = Some(now + REQUEST_GUARD);
        }
    }

    pub fn key_guard(&mut self, key: KeyEvent, now: Instant) -> Option<bool> {
        if self.undrawn || key.kind == KeyEventKind::Release {
            return None;
        }
        Some(self.holds(now))
    }

    pub fn holds(&mut self, now: Instant) -> bool {
        if self.undrawn {
            return true;
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Down,
    Drag,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelTarget {
    Transcript,
    Agents,
    Request,
    Prompt,
    Popup,
}

pub fn wheel_target(
    view: layout::Viewport,
    popup: Option<Rect>,
    column: u16,
    row: u16,
) -> Option<WheelTarget> {
    let hit = |rect: Rect| {
        rect.width > 0
            && rect.height > 0
            && column >= rect.x
            && column < rect.right()
            && row >= rect.y
            && row < rect.bottom()
    };
    if popup.is_some_and(hit) {
        return Some(WheelTarget::Popup);
    }
    if hit(view.tail) {
        return Some(WheelTarget::Transcript);
    }
    if hit(view.agents) {
        return Some(WheelTarget::Agents);
    }
    if hit(view.request) {
        return Some(WheelTarget::Request);
    }
    if hit(view.prompt) {
        return Some(WheelTarget::Prompt);
    }
    None
}

#[derive(Debug, Clone)]
enum Input {
    Key(KeyEvent),
    Paste(String),
    Wheel(isize, u16, u16),
    Mouse(Press, u16, u16),
    Resize,
    Focus(bool),
}

#[derive(Debug, Clone, Default)]
pub struct HistoryEmission {
    pub rows: Vec<Line<'static>>,
    pub ids: Vec<BlockId>,
    pub runs: Vec<(BlockId, usize)>,
}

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
        output
            .rows
            .extend(renderer.render_inline_history(item, now, width));
        output.rows.push(Line::default());
    }
    Some(output)
}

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trail {
    parents: Vec<String>,
}

impl Trail {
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

    pub fn navigate(&mut self, state: &AppState, current: Option<&str>, target: &str) {
        let ancestry = Self::for_session(state, target);
        if !ancestry.is_empty() {
            *self = ancestry;
        } else if state.task_parent(target).is_none()
            && self.parents.first().map(String::as_str) == Some(target)
        {
            self.parents.clear();
        } else {
            self.enter(current, target);
        }
    }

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum BackOutcome {
    DismissedPopup,
    LeftAgents,
    PopOverlay,
    LeaveChild(String),
    Nothing,
}

#[derive(Debug, Clone, Default)]
struct View {
    popup: Option<Popup>,
    popup_dismissed: bool,
    trail: Trail,
    file_query: Option<String>,
    agent_focus: Option<AgentFocus>,
    agent_focus_rev: u64,
    agent_scroll: usize,
    agent_space: Option<(u16, u16)>,
    last_interrupt: Option<Instant>,
}

#[derive(Debug, Clone)]
enum AgentFocus {
    Session(String),
    Task(String),
}

impl View {
    fn in_child(&self, state: &AppState) -> bool {
        !self.trail.is_empty()
            || state
                .active_session()
                .and_then(|id| state.task_parent(id))
                .is_some()
    }

    fn key_context(&self, state: &AppState) -> KeyContext {
        let mut context = key_context(state, self.popup.is_some());
        context.slash_popup = context.popup
            && self
                .popup
                .as_ref()
                .is_some_and(|popup| popup.kind != composer::PopupKind::Mention);
        context.in_child = self.in_child(state);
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
        if let Some(idx) = idx.filter(|idx| *idx < panel.agents.len())
            && let Some((budget, width)) = self.agent_space
        {
            self.agent_scroll =
                agents::window(panel, Some(idx), Some(self.agent_scroll), budget, width).start;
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
        if self.agent_space.is_some_and(|(rows, _)| rows == 0)
            || !down_reaches_agents(state, &panel)
        {
            return false;
        }
        self.focus_agent(
            &panel,
            initial_agent_focus(&panel),
            state.composer.revision(),
        );
        true
    }

    fn back(&mut self, state: &AppState) -> BackOutcome {
        let overlay = !state.overlays.is_empty();
        let form = !state.requests.forms().is_empty()
            && state.requests.form_in(&state.request_scope()).is_some();
        if !overlay && !form && self.popup.take().is_some() {
            self.popup_dismissed = true;
            return BackOutcome::DismissedPopup;
        }
        let panel = agents::panel(state);
        if self.active_agent_index(state, &panel).is_some() {
            self.clear_agent_focus();
            return BackOutcome::LeftAgents;
        }
        self.clear_agent_focus();
        if overlay {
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
                let id = surface_rows(state, surface)
                    .items()
                    .get(surface.selected())
                    .map(|row| row.id.clone());
                Some(id)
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
            surface.clear_selection();
        }
    }
    effects
}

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
    #[cfg(unix)]
    input_wake: Option<std::io::PipeWriter>,
    input_thread: Option<std::thread::JoinHandle<()>>,
    effect_tx: UnboundedSender<Msg>,
    queues: Queues,
    effect_tasks: tokio::task::JoinSet<()>,
    inflight: Arc<Mutex<HashMap<String, bool>>>,
    effects: Vec<Effect>,
    sandbox: Option<crate::sandbox::Sandbox>,
    stats_task: Option<tokio::task::JoinHandle<()>>,
    stats_directory: Option<String>,
    stats_polled: Option<Instant>,
    keymap: KeyMap,
    keys: KeyState,
    guard: RequestGuard,
    guard_held: bool,
    view: View,
    mode: ScreenMode,
    remote: bool,
    page_rows: usize,
    overlay_rows: usize,
    quit: bool,
    dirty: bool,
    drawn: tokio::time::Instant,
    focused: bool,
    caret: (bool, tokio::time::Instant),
    orb: (Duration, tokio::time::Instant),
    attention: bool,
    tail_rows: (u16, u64, usize),
    emitted: Option<String>,
    banner_committed: bool,
    banner_visible: bool,
    reemit_all: bool,
    history_view: bool,
    shell_view: Option<crate::shell_view::ShellView>,
    mouse_view: Option<layout::Viewport>,
    popup_area: Option<Rect>,
    select_map: select::Map,
    selection: Option<select::Selection>,
    last_buffer: Option<ratatui::buffer::Buffer>,
    last_width: u16,
    last_height: u16,
    terminal_title: bool,
    reasoning_touched: BTreeSet<String>,
    log: Logger,
    version: String,
    started_at: Option<Instant>,
}

impl Runtime {
    pub(crate) async fn start(
        client: Client,
        events: &mut EventClient,
        args: LaunchArgs,
    ) -> Result<Self, String> {
        let sandbox = crate::sandbox::Sandbox::from_args(&args)?;
        let started_at = Instant::now();
        terminal::require_capable(&terminal::environment)?;
        terminal::attach_terminal()?;
        let loaded = crate::config::load();
        let log = if sandbox.is_some() {
            Logger::disabled()
        } else {
            Logger::init()
        };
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
            Err(error) if sandbox.is_some() => return Err(error),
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
        let theme = themed(theme, &settings).with_sandbox(sandbox.is_some());
        ratatui::crossterm::style::force_color_output(theme.color_tier() != ColorTier::Mono);
        let terminal = TerminalSession::start_with_config(
            config.terminal.kitty_keyboard,
            config.terminal.title.unwrap_or(false),
            mode,
        )
        .map_err(|error| format!("could not start the terminal: {error}"))?;
        let version = args
            .version
            .clone()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| wiring::VERSION.to_string());
        if sandbox.is_none() {
            crate::logging::install_panic_hook(log.clone());
            log.event(&format!(
                "start plasma {} built={} pid={} session={}",
                version,
                std::env::current_exe()
                    .and_then(std::fs::metadata)
                    .and_then(|metadata| metadata.modified())
                    .ok()
                    .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |elapsed| elapsed.as_secs()),
                std::process::id(),
                session_id.as_deref().unwrap_or("-")
            ));
        }

        let (inbox_tx, inbox) = tokio::sync::mpsc::unbounded_channel();
        let (input_tx, inputs) = tokio::sync::mpsc::unbounded_channel();
        let input_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(unix)]
        let (wake_rx, input_wake) = match std::io::pipe() {
            Ok((rx, tx)) => (Some(rx), Some(tx)),
            Err(_) => (None, None),
        };
        #[cfg(unix)]
        let input_thread = Some(spawn_input(input_tx, Arc::clone(&input_stop), wake_rx));
        #[cfg(not(unix))]
        let input_thread = Some(spawn_input(input_tx, Arc::clone(&input_stop)));
        let client = Arc::new(client);
        let mut effect_tasks = tokio::task::JoinSet::new();
        let queues = Queues::spawn(&client, &inbox_tx, &mut effect_tasks);
        let mut state = AppState {
            sandbox: sandbox.is_some().then(|| args.sandbox.clone()).flatten(),
            keybinds: keymap.labels(),
            configured_subagent_rows: config.subagent_rows,
            configured_thinking: config.session.thinking,
            configured_motion: config.motion,
            screen: mode,
            ..AppState::default()
        };
        state.composer.set_process(wiring::process_tag());
        update(&mut state, Msg::SettingsLoaded(settings));
        if let Some(session_id) = session_id {
            update(&mut state, Msg::SelectSession { session_id });
        }
        if let Some(session_id) = state.active_session().map(str::to_string) {
            let visible = state.reasoning_default();
            state.overlays.set_reasoning_visible(&session_id, visible);
        }
        let effects = vec![Effect::FetchLocation, Effect::FetchConfig];
        let theme = theme.with_motion(state.motion());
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
            #[cfg(unix)]
            input_wake,
            input_thread,
            queues,
            effect_tasks,
            effect_tx: inbox_tx,
            inflight: Arc::default(),
            effects,
            sandbox,
            stats_task: None,
            stats_directory: None,
            stats_polled: None,
            keymap,
            keys: KeyState::default(),
            guard: RequestGuard::default(),
            guard_held: false,
            view: View::default(),
            mode,
            remote,
            page_rows: 0,
            overlay_rows: 0,
            quit: false,
            dirty: true,
            drawn: tokio::time::Instant::now(),
            focused: true,
            caret: (true, tokio::time::Instant::now()),
            orb: (Duration::ZERO, tokio::time::Instant::now()),
            attention: false,
            tail_rows: (0, 0, 0),
            emitted: None,
            banner_committed: false,
            banner_visible: true,
            reemit_all: false,
            history_view: false,
            shell_view: None,
            mouse_view: None,
            popup_area: None,
            select_map: select::Map::default(),
            selection: None,
            last_buffer: None,
            last_width: 80,
            last_height: 24,
            terminal_title: config.terminal.title.unwrap_or(false),
            reasoning_touched: BTreeSet::new(),
            log,
            version,
            started_at: Some(started_at),
        })
    }

    fn display_version(&self) -> &str {
        self.version
            .split_once('+')
            .map_or(self.version.as_str(), |(v, _)| v)
    }

    pub(crate) async fn run(mut self, mut events: EventClient) -> Result<(), String> {
        self.track_host_session(self.state.active_session());
        let welcome_step = welcome_tick_for(self.remote);
        let mut next_tick = tokio::time::Instant::now() + tick_period_for(true, self.remote);
        let mut next_welcome = tokio::time::Instant::now() + welcome_step;
        let mut was_animating = false;
        self.spawn_effects();
        let result = loop {
            let animate_welcome = self.focused
                && self.theme.orb_moves()
                && self.orb.1.elapsed() < ORB_AWAKE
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
                && self.theme.motion()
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
            let now = tokio::time::Instant::now();
            if let Some(redraws) = ticked {
                next_tick = now + tick_period_for(redraws, self.remote);
            } else if self.dirty && !frame {
                next_tick = next_tick.min(now + draw_wait(now.duration_since(self.drawn)));
            }
            self.spawn_effects();
            if self.quit {
                break Ok(());
            }
            if frame && (self.dirty || ticked.is_some()) {
                let size = match self.terminal.read_size() {
                    Ok(size) => size,
                    Err(error) => break Err(format!("could not read terminal size: {error}")),
                };
                if self.dirty || self.terminal.size_changed(size) {
                    if let Err(error) = self.draw(size) {
                        break Err(format!("render failed: {error}"));
                    }
                    self.guard.drawn(Instant::now());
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
        };
        update(&mut self.state, Msg::Shutdown);
        if let Some(task) = self.stats_task.take() {
            task.abort();
        }
        self.effect_tasks.abort_all();
        self.input_stop
            .store(true, std::sync::atomic::Ordering::Release);
        #[cfg(unix)]
        drop(self.input_wake.take());
        self.inputs.close();
        if let Some(handle) = self.input_thread.take() {
            let _ = handle.join();
        }
        self.terminal.restore();
        if self.sandbox.is_none()
            && result.is_ok()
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

    fn track_host_session(&self, id: Option<&str>) {
        if self.sandbox.is_none() {
            terminal::record_tmux_session(id);
        }
    }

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
        if is_user_action(&input) || matches!(input, Input::Focus(true)) {
            self.orb = (
                orb_played(self.orb.0, self.orb.1.elapsed()),
                tokio::time::Instant::now(),
            );
        }
        if is_user_action(&input) && !self.focused {
            self.focused = true;
            self.write_title(false);
            self.dirty = true;
        }
        match input {
            Input::Key(key) => {
                if self.selection.take().is_some() {
                    self.dirty = true;
                }
                self.watch_request();
                let Some(held) = self.guard.key_guard(key, Instant::now()) else {
                    return;
                };
                self.guard_held = held;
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
                if self.selection.take().is_some() {
                    self.dirty = true;
                }
                self.watch_request();
                if !self.guard.undrawn {
                    self.guard_held = self.guard.holds(Instant::now());
                    self.paste(&text);
                }
            }
            Input::Wheel(delta, column, row) => self.wheel(delta, column, row),
            Input::Mouse(press, column, row) => self.mouse(press, column, row),
            Input::Resize => {
                self.keys.cancel();
                self.selection = None;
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
        let head = if self.history_view || self.shell_view.is_some() {
            None
        } else {
            request_head(&self.state)
        };
        self.guard.watch(head);
    }

    fn paste(&mut self, text: &str) {
        if self.history_view || self.shell_view.is_some() {
            return;
        }
        let (text, notice) = paste_text(text);
        if let Some(msg) = notice {
            self.send(msg);
        }
        if text.is_empty() {
            return;
        }
        let context = self.context();
        if context.form && !context.guard {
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
                Action::Back | Action::ClearDraft => {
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
                match self.terminal.prepare_reemit() {
                    Ok(true) => {
                        self.renderer.reset();
                        self.emitted = None;
                        self.banner_committed = false;
                        self.banner_visible = true;
                        self.reemit_all = true;
                    }
                    Ok(false) => {}
                    Err(error) => self
                        .log
                        .event(&format!("could not redraw the screen: {error}")),
                }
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
                        self.display_version(),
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
            Action::ToggleShell if self.sandbox.is_some() => self.send(Msg::Notice {
                text: "host shell is unavailable in sandbox mode".into(),
                error: true,
            }),
            Action::ToggleShell => {
                self.view.clear_agent_focus();
                self.state.home_sel = None;
                self.state.home_on = false;
                self.state.home_return = None;
                self.state.home_return_rev = None;
                self.state.composer.editor_mut().toggle_shell();
                self.refresh_popup();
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
                    (s, b) => format!(
                        "{} background tasks ({s} {}, {b} bg)",
                        s + b,
                        if s == 1 { "subagent" } else { "subagents" },
                    ),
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
            Some(Overlay::Mcp | Overlay::Questions) => {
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
        if let Some((idx, _)) =
            unicode_segmentation::UnicodeSegmentation::grapheme_indices(filter.as_str(), true)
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
            let page = if self.overlay_rows > 1 {
                self.overlay_rows - 1
            } else {
                usize::from(overlays::OVERLAY_ROWS).saturating_sub(1).max(1)
            };
            self.send(Msg::OverlayMove {
                delta: delta.saturating_mul(page as isize),
            });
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
            self.terminal.set_inline_mouse(true);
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
            );
        }
        self.send(Msg::ScrollTranscript { delta });
        if self.state.scroll.at_top() {
            self.send(Msg::LoadOlder);
        }
    }

    fn wheel(&mut self, delta: isize, column: u16, row: u16) {
        if self.selection.take().is_some() {
            self.dirty = true;
        }
        if let Some(view) = &mut self.shell_view {
            view.scroll.scroll(delta);
            self.dirty = true;
            return;
        }
        if self.history_view {
            self.scroll_transcript(delta);
            return;
        }
        if self.mode != ScreenMode::Fullscreen {
            return;
        }
        if !self.state.overlays.is_empty() {
            self.send(Msg::OverlayMove {
                delta: delta.signum(),
            });
            return;
        }
        let target = self
            .mouse_view
            .and_then(|view| wheel_target(view, self.popup_area, column, row));
        match target {
            Some(WheelTarget::Popup) => {
                if let Some(popup) = &mut self.view.popup {
                    popup.move_selection(delta.signum());
                    self.dirty = true;
                }
            }
            Some(WheelTarget::Agents) => {
                let panel = agents::panel(&self.state);
                let budget = self.view.agent_space.map_or(0, |(rows, _)| rows);
                let max_start = panel.agents.len().saturating_sub(usize::from(budget));
                self.view.agent_scroll = self
                    .view
                    .agent_scroll
                    .saturating_add_signed(delta.signum())
                    .min(max_start);
                self.dirty = true;
            }
            Some(WheelTarget::Request) => {
                self.focus_form(delta.signum());
            }
            Some(WheelTarget::Prompt) if self.form_id().is_some() => {
                self.focus_form(delta.signum());
            }
            Some(WheelTarget::Transcript | WheelTarget::Prompt) | None => {
                if self.state.home_visible() {
                    self.send(Msg::HomeMove {
                        delta: delta.signum(),
                    });
                } else {
                    self.scroll_transcript(delta);
                }
            }
        }
    }

    fn mouse(&mut self, press: Press, column: u16, row: u16) {
        if self.mode != ScreenMode::Fullscreen || self.shell_view.is_some() {
            return;
        }
        match press {
            Press::Down => {
                self.selection = select::Selection::start(&self.select_map, column, row);
                self.dirty = true;
            }
            Press::Drag => {
                if let Some(selection) = &mut self.selection {
                    selection.drag(&self.select_map, column, row);
                    self.dirty = true;
                }
            }
            Press::Up => {
                if let Some(selection) = self.selection.take() {
                    if !selection.is_empty()
                        && let Some(buffer) = &self.last_buffer
                    {
                        let copied = selection.text(&self.select_map, buffer);
                        if !copied.is_empty() && terminal::write_clipboard(&copied).is_ok() {
                            self.send(Msg::Notice {
                                text: "copied".to_string(),
                                error: false,
                            });
                        }
                    }
                    self.dirty = true;
                }
            }
        }
    }

    fn form_id(&self) -> Option<String> {
        if self.state.requests.forms().is_empty() {
            return None;
        }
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
        let query = self
            .sandbox
            .is_none()
            .then(|| composer::mention_query(&self.state))
            .flatten();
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
        if self.sandbox.is_some() {
            self.send(Msg::Notice {
                text: "host task logs are unavailable in sandbox mode".into(),
                error: true,
            });
            return;
        }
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
            .navigate(&self.state, self.state.active_session(), &session_id);
        self.view.last_interrupt = None;
        self.switch_session(session_id);
        self.view.popup = None;
        self.view.popup_dismissed = true;
        self.view.clear_agent_focus();
    }

    fn switch_session(&mut self, session_id: String) {
        self.view.popup_dismissed = false;
        self.send(Msg::SelectSession { session_id });
    }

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
        let refresh_shell = matches!(&msg, Msg::TasksLoaded { .. })
            || matches!(&msg, Msg::Event(e) if e.event_type == "task.updated");
        let effects = update_preserving_agent_selection(&mut self.state, msg);
        if refresh_shell && let Some(view) = self.shell_view.as_mut() {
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
                    self.renderer
                        .mark_committed(&transcript::revealed_reasoning(&self.state));
                }
            }
        }
        if active_after != active_before {
            self.track_host_session(active_after.as_deref());
            self.view.agent_focus = None;
            self.view.agent_scroll = 0;
            if active_after.is_none() {
                self.view.trail = Trail::default();
            }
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
            if let Some(session_id) = &active_after
                && !self.reasoning_touched.contains(session_id)
            {
                let visible = self.state.reasoning_default();
                self.state
                    .overlays
                    .set_reasoning_visible(session_id, visible);
            }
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
        let is_resources = matches!(&msg, Msg::Event(e) if e.event_type == "resources.updated");
        let resources_before = is_resources.then(|| rendered_resources(&self.state));
        if let Msg::Event(event) = &msg {
            self.log.session_event(event);
        }
        if self.sandbox.is_none()
            && let Msg::LocationLoaded(info) = &msg
        {
            self.location = Some(LocationQuery::directory(info.directory.clone()));
        }
        let effects = self.reduce(msg);
        self.effects.extend(effects);
        if location_loaded {
            self.start_catalog();
            self.poll_system_stats();
        }
        self.refresh_popup();
        if (!is_stats || stats_before != Some(self.state.footer().system_stats))
            && (!is_resources || resources_before != Some(rendered_resources(&self.state)))
        {
            self.dirty = true;
        }
    }

    fn poll_system_stats(&mut self) {
        if self.sandbox.is_some() {
            return;
        }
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
        let client = Arc::clone(&self.client);
        self.stats_task = Some(tokio::spawn(async move {
            let stats =
                crate::system_stats::sample(&client, std::path::Path::new(&directory)).await;
            let _ = tx.send(Msg::SystemStatsLoaded {
                directory,
                stats,
                sampled_at: now_ms(),
            });
        }));
    }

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
            self.effects.push(Effect::FetchSessions { usage_limit: 50 });
        }
        if self.state.home_visible() {
            let effects = plasma_tui_core::home::effects(&mut self.state);
            self.effects.extend(effects);
        }
    }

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
            shell_live = crate::shell_view::live(task);
            if shell_live || crate::shell_view::queued(task) {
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
        while self.effect_tasks.try_join_next().is_some() {}
        for effect in std::mem::take(&mut self.effects) {
            if self.sandbox.is_some()
                && let Some(msg) = crate::sandbox::intercept(&effect)
            {
                self.on_message(msg);
                continue;
            }
            match effect {
                Effect::SetScreen { mode } => {
                    self.set_screen(mode);
                    continue;
                }
                Effect::Quit => {
                    self.quit = true;
                    return;
                }
                Effect::PersistSettings { changed, settings } => {
                    self.apply_settings(&settings);
                    if let Err(error) = crate::state::save_settings(changed, &settings) {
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
                self.queues.push(effect, self.location.clone());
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
            self.effect_tasks.spawn(async move {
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
        if next == ScreenMode::Inline && self.mode == next {
            let _ = self.terminal.clear_scrollback();
        }
        self.renderer.reset();
        self.selection = None;
        self.select_map = select::Map::default();
        self.last_buffer = None;
        self.mouse_view = None;
        self.popup_area = None;
        self.page_rows = 0;
        self.emitted = None;
        self.banner_committed = false;
        self.banner_visible = true;
        self.state.scroll.follow();
        self.state.screen = self.mode;
        self.dirty = true;
    }

    fn apply_settings(&mut self, settings: &plasma_tui_core::Settings) {
        let theme = themed(self.theme, settings).with_motion(self.state.motion());
        if theme != self.theme {
            self.theme = theme;
            self.renderer.set_theme(theme);
            ratatui::crossterm::style::force_color_output(theme.color_tier() != ColorTier::Mono);
        }
        self.dirty = true;
    }

    fn draw(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        self.renderer
            .set_compact(self.state.settings.compact_tools());
        self.terminal.set_inline_bg(self.theme.background());
        let drawn = match self.mode {
            ScreenMode::Fullscreen => self.draw_fullscreen(size),
            ScreenMode::Inline => self.draw_inline(size),
        };
        self.terminal.end_frame()?;
        drawn
    }

    fn note_rows(&mut self, width: u16, rows: usize) {
        let cur = (width, self.renderer.folds(), rows);
        let grew = output_grew(self.tail_rows, cur);
        self.note_output(grew, self.state.scroll.following() && self.focused);
        self.tail_rows = cur;
    }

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
            self.display_version(),
            orb_time(self.orb.0, self.orb.1.elapsed(), self.remote),
            width,
            max_height,
            self.theme,
        )
    }

    fn render_now(&self) -> f64 {
        let now = self.state.connection.now();
        if self.theme.motion() {
            now
        } else {
            (now / 1000.0).floor() * 1000.0
        }
    }

    fn draw_shell_view(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        let width = size.width;
        let now = self.render_now();
        let theme = self.theme;
        let Some(task_id) = self.shell_view.as_ref().map(|view| view.task_id.clone()) else {
            return Ok(());
        };
        let task = self.state.tasks.task(&task_id).cloned();
        let is_live = crate::shell_view::live(task.as_ref());
        let can_stop = crate::shell_view::stoppable(task.as_ref());
        let view_height = match self.mode {
            ScreenMode::Fullscreen => size.height,
            ScreenMode::Inline => layout::inline_height(size.height),
        };
        let header = crate::shell_view::header_line(task.as_ref(), &task_id, now, width, theme);
        let (body_lines, scroll_offset, following, body_h) = {
            let Some(view) = self.shell_view.as_mut() else {
                return Ok(());
            };
            let _ = view.refresh_throttled(
                task.as_ref().and_then(|t| t.log.as_deref()),
                self.state.connection.now(),
            );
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
            crate::shell_view::footer_line_for(is_live, can_stop, following, width, theme)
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
        self.terminal.begin_frame(size, size.height)?;
        if self.shell_view.is_some() {
            return self.draw_shell_view(size);
        }
        let now = self.render_now();
        let panel = agents::panel(&self.state);
        let (_, mut screen) = self.screen(size, &panel, true);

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
            banner,
        );
        self.note_rows(width, tail.rows);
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
        self.mouse_view = Some(view);
        self.popup_area = popup_area(area, view.rule.y, screen.popup.len());
        let prompt_copy = if self.state.overlays.is_empty() && self.form_id().is_none() {
            select::Prompt::Text
        } else {
            select::Prompt::Chrome
        };
        self.select_map = select::selectable(&screen, prompt_copy, area);
        let select_map = &self.select_map;
        let selection = self.selection;
        let mut snapshot = None;
        self.terminal.terminal_mut().draw(|frame| {
            render_screen(frame, &screen, theme);
            snapshot = Some(frame.buffer_mut().clone());
            if let Some(sel) = selection
                && !sel.is_empty()
            {
                sel.paint(select_map, frame.buffer_mut());
            }
        })?;
        self.last_buffer = snapshot;
        Ok(())
    }

    fn draw_inline(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        self.terminal
            .set_inline_mouse(self.shell_view.is_some() || self.history_view);
        let width = size.width;
        self.last_width = width;
        self.last_height = size.height;
        let active = self.state.active_session().map(str::to_string);
        let now = self.render_now();
        if self.shell_view.is_some() || self.history_view {
            self.terminal
                .begin_frame(size, layout::inline_height(size.height))?;
        }
        if self.shell_view.is_some() {
            self.terminal.clear_top()?;
            self.terminal.clear_live_above()?;
            return self.draw_shell_view(size);
        }
        if self.history_view {
            self.banner_visible = false;
            self.terminal.clear_top()?;
            self.terminal.clear_live_above()?;
            let height = layout::inline_height(size.height);
            self.page_rows = usize::from(height.saturating_sub(1));
            let tail = fullscreen_tail(
                &mut self.renderer,
                &mut self.state,
                now,
                width,
                self.page_rows,
            );
            self.note_rows(width, tail.rows);
            let hint = |width| {
                overlays::fit_key_hints(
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
                )
            };
            let hint = self
                .sandbox
                .as_ref()
                .map_or_else(|| hint(width), |s| s.footer(width, self.theme, hint));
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

        let panel = agents::panel(&self.state);
        let (inline, mut screen) = self.screen(size, &panel, false);
        self.terminal.begin_frame(size, inline)?;
        let above = size.height.saturating_sub(inline);
        let can_commit = above >= 2;
        let mut welcome = (!self.banner_committed && !self.state.home_visible())
            .then(|| self.welcome_banner(width, above.max(1)));
        let preview_view = layout::viewport_with_pending(
            Rect::new(0, 0, width, inline),
            u16::try_from(screen.prompt.len()).unwrap_or(1),
            u16::try_from(screen.request.len()).unwrap_or(0),
            screen.live.is_some(),
            u16::try_from(screen.agents.len()).unwrap_or(0),
            u16::try_from(screen.pending.len()).unwrap_or(0),
        );
        let avail_tail = preview_view
            .tail
            .height
            .saturating_sub(u16::from(screen.breadcrumb.is_some()));
        let tail_budget = tail_height_after_todos(avail_tail, screen.todos.len());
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
                    let banner = welcome.take().unwrap_or_default();
                    let mut after = Vec::with_capacity(page.rows.len() + 1);
                    if !banner.is_empty() {
                        after.push(Line::default());
                    }
                    after.extend(page.rows);
                    self.terminal
                        .insert_with_banner(&banner, &after, self.theme.background())?;
                    self.banner_committed = true;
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

        let pre_above_free = if !can_commit || self.state.home_visible() {
            0
        } else if self.banner_committed || self.terminal.inserted() > 0 {
            usize::from(above.saturating_sub(self.terminal.top_filled()))
        } else {
            let banner_rows =
                u16::try_from(welcome.as_ref().map_or(0, Vec::len)).unwrap_or(u16::MAX);
            let origin = if banner_rows == 0 {
                0
            } else if above >= banner_rows {
                banner_rows.saturating_add(1)
            } else {
                above
            };
            usize::from(above.saturating_sub(origin))
        };
        let plan_budget = if screen.breadcrumb.is_some() {
            pre_above_free.max(tail_budget)
        } else {
            tail_budget.saturating_add(pre_above_free)
        };
        let hold_commits = !can_commit || holds_commits(&self.state, self.emitted.as_deref());
        let blocks = self.state.blocks();

        let mut plan = self.renderer.plan_inline_with_keep(
            &blocks,
            &transcript::subagents(&self.state.tasks, self.state.active_session()),
            hold_commits,
            now,
            width,
            plan_budget,
            tail_budget,
        );
        let did_commit = !plan.commit.is_empty() || !plan.stream_commit.is_empty();
        if did_commit {
            let committed = transcript::commit_lines(&plan);
            if !committed.is_empty() {
                if !self.banner_committed && !self.state.home_visible() {
                    let banner = welcome.take().unwrap_or_default();
                    let mut after = Vec::with_capacity(committed.len() + 1);
                    if !banner.is_empty() {
                        after.push(Line::default());
                    }
                    after.extend(committed);
                    self.terminal
                        .insert_with_banner(&banner, &after, self.theme.background())?;
                    self.banner_committed = true;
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
            self.renderer.mark_streamed_rows(&plan.stream_row_advances);
        }

        let mut tail_lines = transcript::tail_lines(&plan);
        if did_commit && !hold_commits && !self.state.home_visible() {
            let post_above_free = usize::from(above.saturating_sub(self.terminal.top_filled()));
            let post_budget = if screen.breadcrumb.is_some() {
                post_above_free.max(tail_budget)
            } else {
                tail_budget.saturating_add(post_above_free)
            };
            if tail_lines.len() > post_budget {
                plan = self.renderer.plan_inline_with_keep(
                    &blocks,
                    &transcript::subagents(&self.state.tasks, self.state.active_session()),
                    false,
                    now,
                    width,
                    post_budget,
                    tail_budget,
                );
                if !plan.commit.is_empty() || !plan.stream_commit.is_empty() {
                    let committed = transcript::commit_lines(&plan);
                    if !committed.is_empty() {
                        self.terminal.clear_top()?;
                        self.terminal
                            .insert_with_bg(&committed, self.theme.background())?;
                        self.note_output(true, self.focused);
                    }
                    self.renderer.mark_committed(&plan.commit_ids());
                    self.renderer.mark_committed_runs(&plan.commit_runs);
                    self.renderer.mark_streamed(&plan.stream_advances);
                    self.renderer.mark_streamed_rows(&plan.stream_row_advances);
                }
                tail_lines = transcript::tail_lines(&plan);
            }
        }
        if self.focused {
            self.note_output(false, true);
        }

        let mut painted_top = false;
        let mut tail_from_top = false;
        let mut live_origin: Option<u16> = None;
        if self.state.home_visible() {
            self.terminal.clear_top()?;
            self.terminal.clear_live_above()?;
            self.banner_visible = false;
        } else if !self.banner_committed {
            let welcome = welcome.take().unwrap_or_default();
            if !welcome.is_empty()
                && self.terminal.inserted() == 0
                && above >= u16::try_from(welcome.len()).unwrap_or(u16::MAX)
            {
                self.terminal
                    .paint_top(&welcome, size, self.theme.background())?;
                painted_top = true;
                if can_commit {
                    live_origin = Some(self.terminal.welcome_rows().saturating_add(1));
                }
            } else if tail_lines.is_empty() && !welcome.is_empty() && self.terminal.inserted() == 0
            {
                tail_lines = welcome;
                tail_from_top = true;
            } else if can_commit {
                live_origin = Some(self.terminal.top_filled());
            }
            self.banner_visible = painted_top || tail_from_top;
            if !painted_top {
                self.terminal.clear_top()?;
            }
        } else {
            self.banner_visible = false;
            if can_commit {
                live_origin = Some(self.terminal.top_filled());
            }
        }
        if !self.state.home_visible() {
            if let Some(origin) = live_origin.filter(|&origin| origin < above) {
                let above_free = usize::from(above - origin);
                let (above_lines, viewport_lines) = split_inline_tail(
                    tail_lines,
                    above_free,
                    tail_budget,
                    screen.breadcrumb.is_some(),
                );
                self.terminal.paint_live_above(
                    &above_lines,
                    origin,
                    size,
                    self.theme.background(),
                )?;
                tail_lines = viewport_lines;
            } else {
                self.terminal.clear_live_above()?;
            }
        }
        screen.tail = tail_lines;
        screen.status = self.status_line(pending(&self.state), width, &panel);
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

    fn screen(
        &mut self,
        size: ratatui::layout::Size,
        panel: &agents::AgentPanel,
        include_status: bool,
    ) -> (u16, Screen) {
        let width = size.width;
        let height = match self.mode {
            ScreenMode::Inline => {
                let base = layout::inline_height(size.height);
                if self.state.overlays.top() == Some(Overlay::Settings) {
                    let target = overlays::SETTINGS_OVERLAY_ROWS.saturating_add(6);
                    size.height
                        .saturating_sub(1)
                        .min(target)
                        .max(base)
                        .min(size.height)
                } else {
                    base
                }
            }
            ScreenMode::Fullscreen => size.height,
        };
        let now = self.render_now();
        let live = if self.view.in_child(&self.state) {
            let hint = if self.keymap.interrupt == Chord::Plain(KeyCode::Esc)
                || self.keymap.interrupt == Chord::None
            {
                "esc back".to_owned()
            } else {
                format!("{} interrupt  esc back", self.keymap.interrupt.label())
            };
            agents::working_hint(&self.state, now, &hint, width, self.theme)
        } else {
            let interrupt = self.keymap.interrupt.label();
            agents::working(&self.state, now, &interrupt, width, self.theme)
        };
        let agent_index = self.view.active_agent_index(&self.state, panel);
        let preferred_rows = panel.preferred_rows(self.state.subagent_rows(), width);
        let requested = !self.state.requests.forms().is_empty()
            && self
                .state
                .requests
                .form_in(&self.state.request_scope())
                .is_some();
        let pending = self.state.pending_prompts();
        let pending_rows = u16::try_from(pending.len()).unwrap_or(3).min(3);
        let rows = dialog_height(
            width,
            height,
            live.is_some(),
            usize::from(preferred_rows),
            pending_rows,
        );
        let filter = self.dialog_filter();
        let (head_rows, tail_rows) = dialog_chrome(rows, filter.is_some(), true);
        let overlay = self.overlay(width, rows.saturating_sub(head_rows + tail_rows));
        let (prompt, prompt_cursor, rule) = match &overlay {
            Some(view) => (
                dialog_contents(view, filter, rows, self.theme),
                None,
                layout::titled_rule(&view.title, width, self.theme),
            ),
            None => {
                let (prompt, cursor) = composer_contents_with_cursor(
                    &self.state,
                    width,
                    rows,
                    self.theme,
                    agent_index.is_none(),
                    self.caret.0,
                );
                (
                    prompt,
                    cursor,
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
                )
            }
        };
        self.overlay_rows = overlay.as_ref().map_or(0, |view| view.lines.len());
        let prompt_rows = u16::try_from(prompt.len()).unwrap_or(u16::MAX);
        let panel_height = |live| match self.mode {
            ScreenMode::Inline => layout::inline_panel_height(
                size.height,
                prompt_rows,
                live,
                preferred_rows,
                pending_rows,
            )
            .max(height),
            ScreenMode::Fullscreen => height,
        };
        let live = live.or_else(|| {
            agents::finished_line(&self.state, width, self.theme).filter(|_| {
                overlay.is_none()
                    && !requested
                    && closing_row_fits(
                        width,
                        panel_height(true),
                        prompt_rows,
                        preferred_rows,
                        pending_rows,
                    )
            })
        });
        let height = panel_height(live.is_some());
        let view = layout::viewport_with_pending(
            Rect::new(0, 0, width, height),
            prompt_rows,
            0,
            live.is_some(),
            preferred_rows,
            pending_rows,
        );
        let budget = view.agents.height;
        self.view.agent_space = Some((budget, width));
        if budget == 0 && agent_index.is_some() {
            self.view.clear_agent_focus();
            return self.screen(size, panel, include_status);
        }
        let shown = agents::window(
            panel,
            agent_index,
            agent_index.map(|_| self.view.agent_scroll),
            budget,
            width,
        );
        self.view.agent_scroll = shown.start;
        let agents =
            agents::panel_lines_in(panel, agent_index, shown, budget, now, width, self.theme);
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
        (
            height,
            Screen {
                breadcrumb: self.breadcrumb(width),
                tail: Vec::new(),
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
                prompt_cursor,
                status: if include_status {
                    self.status_line(self::pending(&self.state), width, panel)
                } else {
                    Line::default()
                },
            },
        )
    }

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
            self.display_version(),
            area.width,
            height,
            self.theme,
        )
    }

    fn retry_line(&self, width: u16) -> Option<Line<'static>> {
        let notice = self.state.retry_notice()?;
        layout::border_notice(notice, width.saturating_sub(4) / 2, self.theme)
    }

    fn dialog_filter(&self) -> Option<&str> {
        let surface = self.state.overlays.top_surface()?;
        surface.kind().filterable().then(|| surface.filter())
    }

    fn overlay(&self, width: u16, rows: usize) -> Option<OverlayView> {
        overlays::view_in(
            &self.state,
            self.render_now(),
            width.saturating_sub(layout::COMPOSER_INSET),
            rows,
            self.theme,
        )
    }

    fn breadcrumb(&self, width: u16) -> Option<Line<'static>> {
        let active = self.state.active_session()?;
        let fallback;
        let parents = if self.view.trail.is_empty() {
            fallback = Trail::for_session(&self.state, active);
            fallback.parents()
        } else {
            self.view.trail.parents()
        };
        if parents.is_empty() {
            return None;
        }
        let mut parts: Vec<String> = parents
            .iter()
            .map(|session_id| session_label(&self.state, session_id))
            .collect();
        parts.push(session_label(&self.state, active));
        let text = format!(
            "{}   esc back",
            parts.join(&format!(" {} ", self.theme.arrow()))
        );
        Some(transcript::omitted_line(&text, width, self.theme))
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
            resources: footer.resources.as_ref(),
        };
        if let Some(sandbox) = &self.sandbox {
            return sandbox.footer(width, self.theme, |room| {
                layout::status_line(&input, room, self.theme)
            });
        }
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

pub fn draw_wait(since_draw: Duration) -> Duration {
    DRAW_GAP.saturating_sub(since_draw)
}

pub fn tick_period(redraws: bool) -> Duration {
    tick_period_for(redraws, false)
}

pub fn tick_period_for(redraws: bool, remote: bool) -> Duration {
    if !redraws {
        IDLE_TICK
    } else if remote {
        REMOTE_TICK
    } else {
        TICK
    }
}

pub fn welcome_tick_for(remote: bool) -> Duration {
    if remote {
        REMOTE_WELCOME_TICK
    } else {
        WELCOME_TICK
    }
}

fn orb_played(played: Duration, awake: Duration) -> Duration {
    played + awake.min(ORB_AWAKE)
}

pub fn orb_time(played: Duration, awake: Duration, remote: bool) -> f64 {
    let ms = orb_played(played, awake).as_millis();
    (ms - ms % welcome_tick_for(remote).as_millis()) as f64
}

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

fn split_inline_tail(
    tail_lines: Vec<Line<'static>>,
    above_free: usize,
    viewport_budget: usize,
    has_breadcrumb: bool,
) -> (Vec<Line<'static>>, Vec<Line<'static>>) {
    if above_free == 0 || tail_lines.is_empty() {
        return (Vec::new(), tail_lines);
    }
    if has_breadcrumb && tail_lines.len() > above_free {
        return (Vec::new(), tail_lines);
    }
    let total_room = above_free.saturating_add(viewport_budget);
    let visible = if total_room > 0 && tail_lines.len() > total_room {
        let skip = tail_lines.len() - total_room;
        tail_lines.into_iter().skip(skip).collect()
    } else {
        tail_lines
    };
    if visible.len() <= above_free {
        (visible, Vec::new())
    } else {
        let mut above = visible;
        let rest = above.split_off(above_free);
        (above, rest)
    }
}

fn session_label(state: &AppState, session_id: &str) -> String {
    state
        .sessions
        .get(session_id)
        .and_then(|summary| summary.title.clone())
        .unwrap_or_else(|| "main".to_string())
}

fn down_reaches_agents(state: &AppState, panel: &agents::AgentPanel) -> bool {
    let selectable =
        panel.agents.len() > 1 || (panel.agents.len() == 1 && !panel.agents[0].current);
    selectable
        && editor_at_last_line(state.composer.editor())
        && !state.composer.editor().browsing_history()
}

fn initial_agent_focus(panel: &agents::AgentPanel) -> Option<usize> {
    if panel.agents.is_empty() {
        return None;
    }
    if panel.agents[0].current {
        (panel.agents.len() > 1).then_some(1)
    } else {
        Some(0)
    }
}

fn paste_text(text: &str) -> (String, Option<Msg>) {
    let (text, truncated) = prepare_paste(text);
    let notice = truncated.then(|| Msg::Notice {
        text: format!("paste cut to {PASTE_LIMIT} characters"),
        error: true,
    });
    (text, notice)
}

fn paste_into_overlay(state: &mut AppState, text: &str) -> Option<Msg> {
    let single: String = text.chars().filter(|&c| c != '\n' && c != '\r').collect();
    if single.is_empty() {
        return None;
    }
    match state.overlays.top() {
        Some(Overlay::Mcp | Overlay::Questions | Overlay::Goal | Overlay::Settings) | None => None,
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

type RenderedResources = (
    Option<(bool, u32, u32, Option<(String, String, u8)>)>,
    Option<(bool, String, String, String, bool)>,
);

pub fn rendered_resources(state: &AppState) -> RenderedResources {
    let footer = state.resource_status.as_ref().map(|status| {
        let mem = (status.mem_limit_bytes > 0).then(|| {
            let pct = ((u128::from(status.mem_used_bytes) * 100)
                / u128::from(status.mem_limit_bytes))
            .min(100) as u8;
            let bucket = if pct >= 95 {
                2
            } else if pct >= 80 {
                1
            } else {
                0
            };
            (
                layout::compact_bytes(status.mem_used_bytes),
                layout::compact_bytes(status.mem_limit_bytes),
                bucket,
            )
        });
        (status.enabled, status.active, status.queued, mem)
    });
    let settings = state
        .overlays
        .surface(Overlay::Settings)
        .and(state.location.config.resources.as_ref())
        .map(|res| {
            (
                res.enabled,
                res.environment.clone(),
                res.memory.clone(),
                res.cpu.clone(),
                res.persisted,
            )
        });
    (footer, settings)
}

pub fn tick_redraws(state: &AppState) -> bool {
    if !state.connection.is_connected() {
        return false;
    }
    if state.starting_turn().is_some()
        || state
            .active_session()
            .is_some_and(|session_id| state.sessions.is_running(session_id))
        || state
            .active_session()
            .is_some_and(|session_id| state.requests.pending_for(session_id) > 0)
        || state.home_live()
        || (state.overlays.top() == Some(Overlay::Sessions)
            && state
                .sessions
                .iter()
                .any(|s| s.status == plasma_tui_core::SessionStatus::Running))
        || state.pending_prompts().iter().any(|item| {
            matches!(
                item.phase,
                plasma_tui_core::prompt::PendingPhase::Submitting
                    | plasma_tui_core::prompt::PendingPhase::Preparing
            )
        })
    {
        return true;
    }
    agents::panel(state).running() > 0
        || state
            .blocks()
            .iter()
            .any(|block| matches!(&block.kind, BlockKind::ToolRun(run) if run.live))
}

fn fullscreen_banner_rows(
    state: &AppState,
    version: &str,
    width: u16,
    height: usize,
    theme: Theme,
) -> usize {
    if state.home_visible() {
        return 0;
    }
    crate::home::welcome_lines_in(
        state,
        version,
        0.0,
        width,
        u16::try_from(height).unwrap_or(u16::MAX),
        theme,
    )
    .len()
}

pub fn output_grew(prev: (u16, u64, usize), cur: (u16, u64, usize)) -> bool {
    (prev.0, prev.1) == (cur.0, cur.1) && cur.2 > prev.2
}

pub fn toggle_expand_all(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
) {
    refold_with_banner(renderer, state, now, width, height, 0, |renderer| {
        renderer.set_expand_all(!renderer.expand_all());
    });
}

fn refold_with_banner(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
    banner_rows: usize,
    apply: impl FnOnce(&mut Renderer),
) {
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let items = transcript::sequence(&blocks, &subagents);
    let following = state.scroll.following();
    let held = state.scroll.held();
    let first = (!following).then(|| state.scroll.first_row());
    let anchor = renderer.reflow_anchor(first, state.scroll.total_rows());
    let before = renderer.measure(&items, now, width);
    let head = banner_rows + usize::from(banner_rows > 0 && before > 0);
    let top = (head + before).saturating_sub(height);
    let in_view = renderer
        .newest_call(&items)
        .is_none_or(|rows| head + rows.end > top);
    apply(renderer);
    let after = renderer.measure(&items, now, width);
    state.scroll.measure(head + after, height);
    if !renderer.expand_all() && (following || held) {
        state.scroll.follow();
        return;
    }
    if following {
        match renderer.newest_call(&items).map(|rows| head + rows.start) {
            Some(row) if !in_view || head + after <= row + height => {}
            Some(row) if row < top || row >= top + height / 2 => state.scroll.hold(row),
            _ => state.scroll.hold(top),
        }
        return;
    }
    if let Some(row) = anchor.and_then(|anchor| renderer.anchor_row(anchor, head)) {
        state.scroll.jump_to(row);
        return;
    }
    let delta = isize::try_from(after).unwrap_or(isize::MAX)
        - isize::try_from(before).unwrap_or(isize::MAX);
    if delta < 0 {
        state.scroll.scroll(-delta);
    }
}

fn page(rows: usize) -> isize {
    isize::try_from(rows.saturating_sub(2).max(1)).unwrap_or(isize::MAX)
}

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

fn rerun(inflight: &Mutex<HashMap<String, bool>>, k: &str) -> bool {
    let mut busy = inflight.lock().unwrap_or_else(PoisonError::into_inner);
    if busy.get(k) == Some(&true) {
        busy.insert(k.to_owned(), false);
        return true;
    }
    busy.remove(k);
    false
}

type OrderedSender = UnboundedSender<(Effect, Option<LocationQuery>)>;

struct Queues {
    session: OrderedSender,
    mcp: OrderedSender,
}

impl Queues {
    fn spawn(
        client: &Arc<Client>,
        tx: &UnboundedSender<Msg>,
        tasks: &mut tokio::task::JoinSet<()>,
    ) -> Self {
        Self {
            session: spawn_ordered(Arc::clone(client), tx.clone(), tasks),
            mcp: spawn_ordered(Arc::clone(client), tx.clone(), tasks),
        }
    }

    fn push(&self, effect: Effect, location: Option<LocationQuery>) {
        let queue = if wiring::is_mcp_action(&effect) {
            &self.mcp
        } else {
            &self.session
        };
        let _ = queue.send((effect, location));
    }
}

fn spawn_ordered(
    client: Arc<Client>,
    tx: UnboundedSender<Msg>,
    tasks: &mut tokio::task::JoinSet<()>,
) -> OrderedSender {
    let (ordered_tx, mut ordered) =
        tokio::sync::mpsc::unbounded_channel::<(Effect, Option<LocationQuery>)>();
    tasks.spawn(async move {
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

#[cfg(unix)]
enum InputWait {
    Ready,
    Timeout,
    Stop,
}

#[cfg(unix)]
fn wait_for_input(wake_rx: Option<&std::io::PipeReader>) -> InputWait {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::os::fd::AsFd;

    let stdin = io::stdin();
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: 50_000_000,
    };
    let wake_fd = wake_rx.map_or_else(|| stdin.as_fd(), AsFd::as_fd);
    let mut fds = [
        PollFd::new(&stdin, PollFlags::IN),
        PollFd::new(&wake_fd, PollFlags::IN),
    ];
    let watched = if wake_rx.is_some() {
        &mut fds[..]
    } else {
        &mut fds[..1]
    };
    match poll(watched, Some(&timeout)) {
        Ok(_) => {
            if wake_rx.is_some() && !watched[1].revents().is_empty() {
                return InputWait::Stop;
            }
            let revents = watched[0].revents();
            if revents.contains(PollFlags::IN) {
                InputWait::Ready
            } else if revents.intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL) {
                InputWait::Stop
            } else {
                InputWait::Timeout
            }
        }
        Err(rustix::io::Errno::INTR) => InputWait::Timeout,
        Err(_) => InputWait::Ready,
    }
}

fn send_event(tx: &UnboundedSender<Input>, ev: event::Event) -> bool {
    match ev {
        event::Event::Key(key) => tx.send(Input::Key(key)).is_ok(),
        event::Event::Paste(text) => tx.send(Input::Paste(text)).is_ok(),
        event::Event::Resize(_, _) => tx.send(Input::Resize).is_ok(),
        event::Event::FocusGained => tx.send(Input::Focus(true)).is_ok(),
        event::Event::FocusLost => tx.send(Input::Focus(false)).is_ok(),
        event::Event::Mouse(mouse) => {
            let input = match mouse.kind {
                MouseEventKind::ScrollUp => Input::Wheel(-WHEEL_ROWS, mouse.column, mouse.row),
                MouseEventKind::ScrollDown => Input::Wheel(WHEEL_ROWS, mouse.column, mouse.row),
                MouseEventKind::Down(MouseButton::Left) => {
                    Input::Mouse(Press::Down, mouse.column, mouse.row)
                }
                MouseEventKind::Drag(MouseButton::Left) => {
                    Input::Mouse(Press::Drag, mouse.column, mouse.row)
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    Input::Mouse(Press::Up, mouse.column, mouse.row)
                }
                _ => return true,
            };
            tx.send(input).is_ok()
        }
    }
}

fn spawn_input(
    tx: UnboundedSender<Input>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(unix)] wake_rx: Option<std::io::PipeReader>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        while !tx.is_closed() && !stop.load(std::sync::atomic::Ordering::Acquire) {
            if terminal::io_waiting() {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            #[cfg(unix)]
            let poll_timeout = {
                let buffered = {
                    let _guard = terminal::lock_io();
                    match event::poll(Duration::ZERO) {
                        Ok(true) => Some(event::read()),
                        Ok(false) => None,
                        Err(_) => break,
                    }
                };
                if let Some(ready) = buffered {
                    match ready {
                        Ok(ev) => {
                            if !send_event(&tx, ev) {
                                break;
                            }
                            continue;
                        }
                        Err(_) => break,
                    }
                }
                match wait_for_input(wake_rx.as_ref()) {
                    InputWait::Stop => break,
                    InputWait::Timeout => continue,
                    InputWait::Ready => Duration::from_millis(5),
                }
            };
            #[cfg(not(unix))]
            let poll_timeout = Duration::from_millis(10);
            if stop.load(std::sync::atomic::Ordering::Acquire) {
                break;
            }
            if terminal::io_waiting() {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let ready = {
                let _guard = terminal::lock_io();
                match event::poll(poll_timeout) {
                    Ok(true) => Some(event::read()),
                    Ok(false) => None,
                    Err(_) => break,
                }
            };
            let Some(ready) = ready else {
                continue;
            };
            match ready {
                Ok(ev) => {
                    if !send_event(&tx, ev) {
                        break;
                    }
                }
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
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn question_replay() -> std::io::Result<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                let asked = loop {
                    let Ok(n @ 1..) = sock.read(&mut chunk).await else {
                        return;
                    };
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf);
                    let Some((head, _)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let len = head
                        .to_ascii_lowercase()
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
                        .unwrap_or(0);
                    if buf.len() >= head.len() + 4 + len {
                        break text.contains(r#""role":"tool""#);
                    }
                };
                let (delta, finish) = if asked {
                    (json!({ "content": "ok" }), "stop")
                } else {
                    let args = json!({
                        "questions": [{ "question": "Which db?", "options": ["pg", "sqlite"] }],
                        "blocking": false
                    });
                    (
                        json!({ "tool_calls": [{ "index": 0, "id": "call_1", "type": "function",
                            "function": { "name": "question", "arguments": args.to_string() } }] }),
                        "tool_calls",
                    )
                };
                let body = [
                    json!({ "choices": [{ "index": 0, "delta": delta }] }),
                    json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": finish }] }),
                    json!({ "choices": [], "usage": { "prompt_tokens": 10, "completion_tokens": 3 } }),
                ]
                .map(|c| format!("data: {c}\n\n"))
                .concat();
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
                let _ = sock
                    .write_all(format!("{head}{body}data: [DONE]\n\n").as_bytes())
                    .await;
            }
        });
        Ok(url)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_waiting_mcp_login_holds_back_only_later_mcp_actions()
    -> Result<(), Box<dyn std::error::Error>> {
        use plasma_kernel::local::{Local, Opts};
        use plasma_kernel::{Config, Kernel};
        use plasma_protocol::{
            FormValue, InputIntent, ModelRef, ModelSelectionUpdate, PromptRequest,
            SessionCreateRequest,
        };
        use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};

        const WAIT: Duration = Duration::from_secs(5);
        let hanging = TcpListener::bind("127.0.0.1:0").await?;
        let mcp_url = format!("http://{}/mcp", hanging.local_addr()?);
        let (reached_tx, mut reached) = tokio::sync::mpsc::unbounded_channel();
        let hanging = tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((sock, _)) = hanging.accept().await {
                held.push(sock);
                let _ = reached_tx.send(());
            }
        });

        let tmp = tempfile::tempdir()?;
        let data = tmp.path().join("data");
        let mut cfg = Config::new(
            vec![Provider {
                name: "local".into(),
                wire: Wire::OpenaiChat,
                base_url: question_replay().await?,
                auth: Auth::None,
                headers: Vec::new(),
                models: vec![Model {
                    id: "m".into(),
                    ..Model::default()
                }],
                reasoning: Reasoning::default(),
            }],
            data.join("cred"),
        );
        cfg.model = Some("local/m".into());
        cfg.skill_load = |work| plasma_kernel::skills::scan(&work.join("home"), work);
        cfg.mcp.push(plasma_mcp::ServerCfg {
            name: "slow".into(),
            transport: plasma_mcp::Transport::Http {
                url: mcp_url,
                headers: Vec::new(),
                oauth: None,
            },
            tools: None,
            timeout: Duration::from_secs(10),
            instructions: false,
        });
        let opts = Opts {
            dir: tmp.path().display().to_string(),
            model: cfg.model.clone(),
            config: None,
        };
        let kernel = Kernel::open(&data, cfg)?;
        let local = Local::new(kernel.clone(), opts);
        let client = Arc::new(local.client());
        client.mcp_connect(None, "slow", false).await?;

        let sid = client
            .create_session(&SessionCreateRequest::default())
            .await?
            .id;
        let mut events = local.events();
        events.subscribe().await?;
        let ask = PromptRequest {
            text: "ask me".into(),
            files: Vec::new(),
            id: None,
            delivery: None,
        };
        client.prompt(&sid, &ask).await?;
        while tokio::time::timeout(WAIT, events.next()).await??.event_type
            != "session.execution.succeeded"
        {}
        let form = client.questions().await?.pop().ok_or("no open question")?;

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut tasks = tokio::task::JoinSet::new();
        let queues = Queues::spawn(&client, &tx, &mut tasks);
        let slow = || "slow".to_owned();
        queues.push(Effect::LoginMcp { name: slow() }, None);
        tokio::time::timeout(WAIT, reached.recv()).await?;
        for effect in [
            Effect::ToggleMcp {
                name: slow(),
                connect: true,
            },
            Effect::AdmitPrompt {
                client_id: "c1".into(),
                prompt_id: wiring::prompt_id("c1"),
                intent: InputIntent::Queue,
                session_id: sid.clone(),
                text: "hello".into(),
                files: Vec::new(),
            },
            Effect::ReplyForm {
                session_id: sid.clone(),
                form_id: form.id,
                answer: [("q0".to_owned(), FormValue::String("pg".into()))].into(),
            },
            Effect::SelectModel(ModelSelectionUpdate {
                session_id: Some(sid),
                model: Some(ModelRef {
                    id: "m".into(),
                    provider_id: "local".into(),
                    variant: None,
                }),
                effort: None,
            }),
        ] {
            queues.push(effect, None);
        }

        let done = tokio::time::timeout(WAIT, async {
            [rx.recv().await, rx.recv().await, rx.recv().await]
        })
        .await?;
        assert!(
            matches!(
                &done,
                [
                    Some(Msg::PromptAdmitted { .. }),
                    Some(Msg::FormSettled {
                        cancelled: false,
                        ..
                    }),
                    Some(Msg::ModelSelectionSaved { result: Ok(_), .. })
                ]
            ),
            "{done:?}"
        );
        assert!(rx.try_recv().is_err(), "the login still waits");
        assert_eq!(client.mcp_servers(None).await?[0].status.status, "disabled");

        hanging.abort();
        let login = tokio::time::timeout(WAIT, rx.recv()).await?;
        assert!(
            matches!(&login, Some(Msg::ManageFailed { .. })),
            "{login:?}"
        );
        let toggle = tokio::time::timeout(WAIT, rx.recv()).await?;
        assert!(matches!(&toggle, Some(Msg::McpChanged)), "{toggle:?}");
        kernel.shutdown().await;
        Ok(())
    }

    #[test]
    fn an_oversized_paste_is_cut_with_an_error_notice() {
        let (text, notice) = paste_text(&"a".repeat(PASTE_LIMIT + 1));
        assert_eq!(text.chars().count(), PASTE_LIMIT);
        assert!(matches!(notice, Some(Msg::Notice { error: true, .. })));
        let (text, notice) = paste_text("hi");
        assert_eq!(text, "hi");
        assert!(notice.is_none());
    }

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
        let _ = fullscreen_tail(&mut renderer, &mut state, 100.0, 80, 8);
        update(&mut state, Msg::ScrollTranscript { delta: -1000 });
        let before = fullscreen_tail(&mut renderer, &mut state, 100.0, 80, 8).lines;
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
        let after = fullscreen_tail(&mut renderer, &mut state, 100.0, 80, 8).lines;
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
        let lines = agents::panel_lines(&panel, view.agent_index(&panel), None, 10, 3.0, 80, theme);
        assert!(
            !lines
                .iter()
                .flat_map(|line| &line.spans)
                .any(|span| span.content.contains("enter open"))
        );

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
            assert!(!agents::panel_lines(&panel, index, None, 10, 4.0, 80, theme).is_empty());
            assert_eq!(
                view.agent_open_target(&state, &enter_action(&state, &view)?),
                Some(None)
            );
        }
        Ok(())
    }

    #[test]
    fn the_breadcrumb_names_an_untitled_session_main() {
        let mut state = AppState::default();
        state.sessions.set_metadata("untitled", json!({}));
        assert_eq!(session_label(&state, "untitled"), "main");
        assert_eq!(session_label(&state, "unknown"), "main");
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
        for overlay in [
            Overlay::Mcp,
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

        let mut state = AppState::default();
        state.composer.set_draft("/connect custom");
        update(&mut state, Msg::SubmitPrompt);
        assert_eq!(state.overlays.top(), Some(Overlay::Form));
        assert!(paste_into_overlay(&mut state, "my-\nprovider\r").is_none());
        let form = state.manage.form.as_ref().ok_or("missing custom form")?;
        assert_eq!(form.fields[0].value, "my-provider");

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

        let room = 3;
        let mut view = View {
            agent_space: Some((4, 80)),
            ..View::default()
        };
        let rev = state.composer.revision();
        view.focus_agent(&panel, Some(1), rev);
        assert_eq!(view.agent_scroll, 0);

        view.focus_agent(&panel, Some(room + 1), rev);
        let after_down = view.agent_scroll;
        assert_eq!(
            after_down,
            2,
            "scroll must advance minimally to keep row {} visible",
            room + 1
        );

        view.focus_agent(&panel, Some(room), rev);
        assert_eq!(view.agent_scroll, after_down);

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

        trail.enter(Some("ses_a"), "ses_a");
        assert!(trail.is_empty());

        trail.enter(Some("ses_a"), "ses_b");
        assert_eq!(trail.parents(), ["ses_a"]);
        trail.enter(Some("ses_b"), "ses_c");
        assert_eq!(trail.parents(), ["ses_a", "ses_b"]);

        trail.enter(Some("ses_c"), "ses_b");
        assert_eq!(trail.parents(), ["ses_a"]);

        trail.enter(Some("ses_b"), "ses_d");
        assert_eq!(trail.parents(), ["ses_a", "ses_b"]);

        trail.enter(Some("ses_d"), "ses_a");
        assert!(trail.is_empty());

        for _ in 0..4 {
            trail.enter(Some("ses_a"), "ses_b");
            assert_eq!(trail.parents(), ["ses_a"]);
            trail.enter(Some("ses_b"), "ses_a");
            assert!(trail.is_empty());
        }
    }

    #[test]
    fn escape_in_running_child_returns_safely_and_sibling_hops_keep_parent_trail()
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
            Some(Action::Back),
            "Esc inside a running child session must step back instead of interrupting"
        );
        assert_eq!(view.back(&state), BackOutcome::LeaveChild("parent".into()));
        assert!(view.trail.is_empty());

        view.trail.enter(Some("parent"), "child");
        let custom_map = KeyMap {
            interrupt: Chord::Ctrl(KeyCode::Char('k')),
            ..KeyMap::default()
        };
        assert_eq!(
            keys.dispatch(
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
                &custom_map,
                &view.key_context(&state)
            ),
            Some(Action::Interrupt),
            "non-Esc interrupt binding still interrupts a running child"
        );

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
        let child_c: plasma_protocol::SessionInfo = serde_json::from_value(serde_json::json!({
            "id": "child_c",
            "parentID": "root_a",
            "title": "child c",
            "cost": 0.0,
            "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } },
            "location": { "directory": "/tmp" },
            "time": { "created": 3.0, "updated": 3.0 }
        }))?;
        state.sessions.insert(&root_a);
        state.sessions.insert(&child_b);
        state.sessions.insert(&child_c);
        assert!(Trail::for_session(&state, "root_a").is_empty());
        assert_eq!(Trail::for_session(&state, "child_b").parents(), ["root_a"]);

        let mut sibling_trail = Trail::default();
        sibling_trail.navigate(&state, Some("root_a"), "child_b");
        assert_eq!(sibling_trail.parents(), ["root_a"]);
        sibling_trail.navigate(&state, Some("child_b"), "child_c");
        assert_eq!(sibling_trail.parents(), ["root_a"]);
        sibling_trail.navigate(&state, Some("child_c"), "root_a");
        assert!(sibling_trail.is_empty());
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

        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::Back)
        );
        assert_eq!(view.back(&state), BackOutcome::LeftAgents);
        assert_eq!(view.active_agent_index(&state, &panel), None);
        assert!(!state.overlays.is_empty());
        assert!(view.popup.is_some());
        assert_eq!(state.composer.draft(), "/he");

        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::Back)
        );
        assert_eq!(view.back(&state), BackOutcome::PopOverlay);
        update(&mut state, Msg::PopOverlay);
        assert!(state.overlays.is_empty());
        assert!(view.popup.is_some());
        assert_eq!(state.composer.draft(), "/he");

        assert_eq!(
            keys.dispatch(esc, &map, &view.key_context(&state)),
            Some(Action::PopupDismiss)
        );
        view.popup = None;
        view.popup_dismissed = true;
        assert_eq!(state.composer.draft(), "/he");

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

        state.composer.set_draft("ship the fix");
        let mut view = View::default();
        assert!(view.step_down_into_agents(&state));
        let panel = agents::panel(&state);
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));
        assert_eq!(state.composer.draft(), "ship the fix");
        assert!(view.key_context(&state).agents);

        view.clear_agent_focus();
        state.composer.set_draft("line one\nline two");
        state.composer.editor_mut().set_cursor(4);
        assert!(!view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), None);
        state.composer.editor_mut().move_down_or_history();
        assert_eq!(state.composer.editor().cursor(), 13);

        assert!(view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));
        assert_eq!(state.composer.draft(), "line one\nline two");
        assert_eq!(state.composer.editor().cursor(), 13);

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

        view.move_agent(&state, -1);
        assert_eq!(view.active_agent_index(&state, &panel), Some(0));
        assert_eq!(state.composer.draft(), "hello");

        view.move_agent(&state, -1);
        assert_eq!(view.active_agent_index(&state, &panel), None);
        assert!(!view.key_context(&state).agents);
        assert_eq!(state.composer.draft(), "hello");

        assert!(view.step_down_into_agents(&state));
        assert_eq!(view.active_agent_index(&state, &panel), Some(1));
        assert_eq!(view.back(&state), BackOutcome::LeftAgents);
        assert_eq!(view.active_agent_index(&state, &panel), None);
        assert_eq!(state.composer.draft(), "hello");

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

    #[test]
    fn split_inline_tail_routes_live_rows_to_top_space_before_viewport() {
        let lines = |n: usize| -> Vec<Line<'static>> {
            (0..n).map(|i| Line::from(format!("row {i}"))).collect()
        };
        let text = |rows: &[Line<'static>]| -> Vec<String> {
            rows.iter().map(ToString::to_string).collect()
        };

        assert_eq!(
            split_inline_tail(Vec::new(), 10, 6, false),
            (vec![], vec![])
        );
        let (above, view) = split_inline_tail(lines(3), 0, 6, false);
        assert!(above.is_empty());
        assert_eq!(text(&view), ["row 0", "row 1", "row 2"]);

        let (above, view) = split_inline_tail(lines(3), 14, 6, false);
        assert_eq!(text(&above), ["row 0", "row 1", "row 2"]);
        assert!(view.is_empty());

        let (above, view) = split_inline_tail(lines(6), 4, 3, false);
        assert_eq!(text(&above), ["row 0", "row 1", "row 2", "row 3"]);
        assert_eq!(text(&view), ["row 4", "row 5"]);

        let (above, view) = split_inline_tail(lines(10), 4, 3, false);
        assert_eq!(text(&above), ["row 3", "row 4", "row 5", "row 6"]);
        assert_eq!(text(&view), ["row 7", "row 8", "row 9"]);

        let (above, view) = split_inline_tail(lines(4), 4, 3, true);
        assert_eq!(text(&above), ["row 0", "row 1", "row 2", "row 3"]);
        assert!(view.is_empty());

        let (above, view) = split_inline_tail(lines(5), 4, 3, true);
        assert!(above.is_empty());
        assert_eq!(text(&view), ["row 0", "row 1", "row 2", "row 3", "row 4"]);
    }
}
