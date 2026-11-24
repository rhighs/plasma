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
use crate::keys::{Action, KeyContext, KeyMap, KeyState, WorkflowInput};
use crate::layout::{self, StatusInput};
use crate::logging::{self, Logger};
use crate::overlays;
pub use crate::overlays::OverlayView;
use crate::terminal::{self, TerminalSession};
use crate::theme::{ColorTier, TextRole, Theme};
use crate::transcript::{self, Fold, Renderer};
use crate::wiring::{self, Handshake, HandshakeArgs, Session};
use plasma_protocol::LocationQuery;
use plasma_protocol::client::Client;
use plasma_tui_core::{
    AppState, ApprovalDecision, BlockId, BlockKind, CliConfig, ConnectionStatus, Effect, Msg,
    Notice, Overlay, SERVER_GONE, ScreenMode, TranscriptScroll, WorkflowDialog, prepare_paste,
    search::{Back, Jump, Reading},
    surface_rows, update,
};
use ratatui::Frame;
use ratatui::crossterm::event::{self, KeyEvent, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use std::collections::{BTreeSet, HashMap};
use std::io::IsTerminal;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// The tick that keeps elapsed timers moving while a turn is live. It also
/// bounds how often stream messages can redraw.
const TICK: Duration = Duration::from_millis(33);
/// The least time between a frame and the next one a stream message asks for.
const DRAW_GAP: Duration = Duration::from_millis(16);
/// The tick while nothing moves on screen. It only advances the clock and
/// notices a stop signal, well inside the signal thread's grace period.
const IDLE_TICK: Duration = Duration::from_millis(250);
/// How long the composer cursor stays shown, then hidden, while idle.
const BLINK: Duration = Duration::from_millis(530);
/// Rows one wheel notch scrolls the fullscreen transcript.
const WHEEL_ROWS: isize = 3;
/// How long after a request appears, or after the last typed-ahead key, the
/// keys that would answer it are held back.
const REQUEST_GUARD: Duration = Duration::from_millis(500);

/// Everything one draw pass renders. It is built before the terminal is
/// borrowed, which keeps the borrow of the frame short.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    pub breadcrumb: Option<Line<'static>>,
    pub tail: Vec<Line<'static>>,
    pub request: Vec<Line<'static>>,
    pub popup: Vec<Line<'static>>,
    pub live: Option<Line<'static>>,
    pub pending: Vec<Line<'static>>,
    /// The running-agents panel below the composer.
    pub agents: Vec<Line<'static>>,
    pub rule: Option<Line<'static>>,
    /// The pending retry, set into the right end of the top border.
    pub retry: Option<Line<'static>>,
    /// The client notice, set into the right end of the bottom border.
    pub notice: Option<Line<'static>>,
    pub prompt: Vec<Line<'static>>,
    pub status: Line<'static>,
}

/// A dialog drawn in the composer box: the filter being typed when the list
/// takes one, the rows, then the key hint pinned last. At most `rows` rows.
pub fn dialog_contents(
    view: &OverlayView,
    filter: Option<&str>,
    rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let (head_rows, tail_rows) = dialog_chrome(rows, filter.is_some(), view.footer.is_some());
    let mut head = Vec::new();
    if let Some(filter) = filter.filter(|_| head_rows > 0) {
        head.push(Line::from(vec![
            Span::styled(
                format!("{} ", theme.arrow()),
                theme.style(TextRole::ComposerMarker),
            ),
            Span::styled(
                crate::sanitise::one_line(filter),
                theme.style(TextRole::ComposerText),
            ),
            Span::styled(
                theme.cursor().to_string(),
                theme.style(TextRole::ComposerText),
            ),
        ]));
        head.resize(head_rows, Line::default());
    }
    let mut tail = Vec::new();
    if let Some(footer) = view.footer.as_ref().filter(|_| tail_rows > 0) {
        tail.resize(tail_rows - 1, Line::default());
        tail.push(footer.clone());
    }
    let body = rows.saturating_sub(head_rows + tail_rows);
    head.into_iter()
        .chain(view.lines.iter().take(body).cloned())
        .chain(tail)
        .collect()
}

fn dialog_chrome(rows: usize, filter: bool, footer: bool) -> (usize, usize) {
    let head = usize::from(filter && rows > 1);
    let tail = usize::from(footer && rows > head + 1);
    let gap = usize::from(rows > head + tail + 2);
    (head * (1 + gap), tail * (1 + gap))
}

/// What the composer box holds: a pending permission or form in the active
/// session's scope takes the draft's place, so the question sits where the
/// answer is typed. The rows are wrapped to the box's inner width.
pub fn composer_contents(
    state: &AppState,
    width: u16,
    rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    composer_contents_focused(state, width, rows, theme, true, true)
}

fn composer_contents_focused(
    state: &AppState,
    width: u16,
    rows: usize,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> Vec<Line<'static>> {
    let inner = width.saturating_sub(layout::COMPOSER_INSET);
    let request =
        overlays::request_zone_in(&state.requests, &state.request_scope(), inner, rows, theme);
    if request.is_empty() {
        return composer::prompt_lines_focused(state, inner, theme, focused, caret);
    }
    request
}

/// Who owns the next key press, from the state and the runtime's own view.
pub fn key_context(state: &AppState, popup: bool, workflow: WorkflowInput) -> KeyContext {
    let active = state.active_session();
    let scope = state.request_scope();
    let permission = state.requests.permission_in(&scope).is_some();
    let form = state.requests.form_in(&scope).is_some();
    // An overlay can cover the request zone, so it keeps the keys: a filter
    // typed there must never answer a request the operator cannot see. The
    // request owns the keys again once it is closed.
    let overlay = !state.overlays.is_empty();
    KeyContext {
        // A request drawn in the draft's place owns the keys; the popup of the
        // hidden draft waits until it is answered.
        popup: popup && !permission && !form,
        slash_popup: false,
        overlay,
        sideways: matches!(
            state.overlays.top(),
            Some(Overlay::Inspect | Overlay::Settings)
        ),
        permission: permission && !overlay,
        form: form && !overlay,
        guard: false,
        running: active.is_some_and(|session_id| state.sessions.is_running(session_id)),
        agents: false,
        child: false,
        draft_empty: state.composer.draft().is_empty(),
        shell: state.composer.mode() == plasma_tui_core::Mode::Shell,
        workflow,
        stop_ask: state.stop_ask.is_some(),
        home: !overlay && state.home_navigates(),
        home_selected: state.home_selected().is_some(),
        home_shown: state.home_visible() && state.composer.draft().is_empty(),
    }
}

/// The request that owns the keys: the head permission, else the head form, of
/// the active scope, and none while an overlay covers the request zone.
pub fn request_head(state: &AppState) -> Option<String> {
    if state.requests.permissions().is_empty() && state.requests.forms().is_empty() {
        return None;
    }
    if !state.overlays.is_empty() {
        return None;
    }
    let scope = state.request_scope();
    state
        .requests
        .permission_in(&scope)
        .map(|request| request.id.clone())
        .or_else(|| state.requests.form_in(&scope).map(|form| form.id.clone()))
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

/// Draw a prepared screen. Commits are written before this runs.
pub fn render_screen(frame: &mut Frame<'_>, screen: &Screen, theme: Theme) {
    let area = frame.area();
    if let Some(background) = theme.background() {
        frame
            .buffer_mut()
            .set_style(area, ratatui::style::Style::default().bg(background));
    }
    let view = layout::viewport_with_pending(
        area,
        u16::try_from(screen.prompt.len()).unwrap_or(1),
        u16::try_from(screen.request.len()).unwrap_or(0),
        screen.live.is_some(),
        u16::try_from(screen.agents.len()).unwrap_or(0),
        u16::try_from(screen.pending.len()).unwrap_or(0),
    );
    let breadcrumb_height = u16::from(screen.breadcrumb.is_some()).min(view.tail.height);
    if let Some(breadcrumb) = &screen.breadcrumb
        && breadcrumb_height > 0
    {
        frame.render_widget(
            Paragraph::new(breadcrumb.clone()),
            Rect::new(view.tail.x, view.tail.y, view.tail.width, 1),
        );
    }
    if view.tail.height > breadcrumb_height {
        let tail = Rect::new(
            view.tail.x,
            view.tail.y + breadcrumb_height,
            view.tail.width,
            view.tail.height - breadcrumb_height,
        );
        frame.render_widget(Paragraph::new(tail_rows(&screen.tail, tail.height)), tail);
    }
    if view.request.height > 0 {
        frame.render_widget(
            Paragraph::new(tail_rows(&screen.request, view.request.height)),
            view.request,
        );
    }
    if view.live.height > 0
        && let Some(live) = &screen.live
    {
        frame.render_widget(Paragraph::new(live.clone()), view.live);
    }
    if view.pending.height > 0 {
        frame.render_widget(
            Paragraph::new(head_rows(&screen.pending, view.pending.height)),
            view.pending,
        );
    }
    if view.agents.height > 0 {
        frame.render_widget(
            Paragraph::new(head_rows(&screen.agents, view.agents.height)),
            view.agents,
        );
    }
    if view.rule.height > 0 {
        let rule = screen
            .rule
            .clone()
            .unwrap_or_else(|| layout::rule_line(area.width, theme));
        let [_, corner, _, _] = theme.corners();
        render_border(frame, rule, screen.retry.as_ref(), corner, view.rule, theme);
    }
    if view.prompt.height > 0 {
        let rows: Vec<Line<'static>> = tail_rows(&screen.prompt, view.prompt.height)
            .iter()
            .map(|line| layout::composer_row(line, area.width, theme))
            .collect();
        frame.render_widget(Paragraph::new(rows), view.prompt);
    }
    if view.bottom.height > 0 && view.bottom.y > view.rule.y {
        let [_, _, _, corner] = theme.corners();
        render_border(
            frame,
            layout::composer_bottom(area.width, theme),
            screen.notice.as_ref(),
            corner,
            view.bottom,
            theme,
        );
    }
    frame.render_widget(Paragraph::new(screen.status.clone()), view.status);

    if let Some(rect) = popup_area(area, view.rule.y, screen.popup.len()) {
        frame.render_widget(Clear, rect);
        if let Some(background) = theme.background() {
            frame
                .buffer_mut()
                .set_style(rect, ratatui::style::Style::default().bg(background));
        }
        frame.render_widget(Paragraph::new(screen.popup.clone()), rect);
    }
}

fn render_border(
    frame: &mut Frame<'_>,
    border: Line<'static>,
    notice: Option<&Line<'static>>,
    corner: &'static str,
    area: Rect,
    theme: Theme,
) {
    let Some(notice) = notice else {
        frame.render_widget(Paragraph::new(border), area);
        return;
    };
    let mut notice = notice.clone();
    notice
        .spans
        .push(Span::styled(corner, theme.style(TextRole::ComposerBorder)));
    let width = layout::measured(&notice) as u16;
    let x = area.right().saturating_sub(width).max(area.x);
    frame.render_widget(
        Paragraph::new(border),
        Rect::new(area.x, area.y, x - area.x, 1),
    );
    frame.render_widget(
        Paragraph::new(notice),
        Rect::new(x, area.y, area.right() - x, 1),
    );
}

fn tail_rows(lines: &[Line<'static>], height: u16) -> Vec<Line<'static>> {
    let height = usize::from(height);
    let start = lines.len().saturating_sub(height);
    lines[start..].to_vec()
}

fn head_rows(lines: &[Line<'static>], height: u16) -> Vec<Line<'static>> {
    lines.iter().take(usize::from(height)).cloned().collect()
}

/// One input event from the terminal thread.
#[derive(Debug, Clone)]
enum Input {
    Key(KeyEvent),
    Paste(String),
    /// Wheel rows; negative scrolls toward older output.
    Wheel(isize, u16, u16),
    /// A left-button press, drag or release at a (column, row) cell.
    Mouse(Press, u16, u16),
    Resize,
    Focus(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Down,
    Drag,
    Up,
    Move,
}

/// The page a switch or a re-emit writes to scrollback.
#[derive(Debug, Clone, Default)]
pub struct HistoryEmission {
    pub omitted: Option<Line<'static>>,
    pub rows: Vec<Line<'static>>,
    pub ids: Vec<BlockId>,
    omitted_ids: Vec<BlockId>,
}

/// Render every retained block for the active session. `ctrl+l` uses this so a
/// deliberate re-emit keeps the whole retained window at the new width; unlike
/// a switch it writes no omission line.
pub fn reemit(
    renderer: &mut Renderer,
    state: &AppState,
    now: f64,
    width: u16,
) -> Option<HistoryEmission> {
    state.active_session()?;
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.workflow, state.active_session());
    let mut output = HistoryEmission::default();
    for item in transcript::sequence(&blocks, &subagents)
        .into_iter()
        .take_while(|item| item.complete())
    {
        output.ids.push(item.id().clone());
        output.rows.extend(renderer.render_item(item, now, width));
        output.rows.push(Line::default());
    }
    if renderer.markdown_mut().diagrams_mut().waiting() {
        return None;
    }
    Some(output)
}

/// Render the recent page for one session: the last 50 messages plus the last
/// turn, an omission line when older history exists, and one blank row between
/// blocks. `None` when there is no session or a diagram is still rendering.
pub fn emission(
    renderer: &mut Renderer,
    state: &AppState,
    now: f64,
    width: u16,
) -> Option<HistoryEmission> {
    let emission = state.emission()?;
    let mut output = HistoryEmission {
        omitted: emission
            .omitted_line()
            .map(|line| transcript::omitted_line(line, width, renderer.theme())),
        ..HistoryEmission::default()
    };
    // The page is a suffix of the session's blocks; subagents keep their place
    // inside it, and one spawned before the page stays outside it.
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.workflow, state.active_session());
    let start = emission
        .blocks
        .first()
        .and_then(|first| blocks.iter().position(|block| block.id == first.id))
        .unwrap_or(blocks.len());
    let older: std::collections::HashSet<_> =
        blocks[..start].iter().map(|block| &block.id).collect();
    // Keep a live item and everything after it editable in the viewport.
    for item in transcript::sequence(&blocks, &subagents)
        .into_iter()
        .take_while(|item| item.complete())
    {
        let omitted = match item {
            transcript::Item::Subagent(child) => {
                transcript::anchor(&blocks, child).is_some_and(|anchor| anchor < start)
            }
            _ => older.contains(item.id()),
        };
        if omitted {
            output.omitted_ids.push(item.id().clone());
            continue;
        }
        output.ids.push(item.id().clone());
        output.rows.extend(renderer.render_item(item, now, width));
        output.rows.push(Line::default());
    }
    if renderer.markdown_mut().diagrams_mut().waiting() {
        return None;
    }
    Some(output)
}

/// The session a relaunch reopens: the top of the view, not a subagent's
/// child session the operator drilled into, so prompts after the reload go to
/// the conversation they belong to.
pub fn reload_session<'a>(state: &'a AppState, trail: &'a Trail) -> Option<&'a str> {
    let active = state.active_session()?;
    let mut session = trail.parents().first().map_or(active, String::as_str);
    let mut seen = BTreeSet::new();
    while seen.insert(session) {
        let Some(parent) = state
            .sessions
            .get(session)
            .and_then(|summary| summary.parent_id.as_deref())
        else {
            break;
        };
        session = parent;
    }
    Some(session)
}

/// What a relaunch reopens: the session [`reload_session`] names, else the
/// empty prompt in the resolved directory. `None` before either is known.
pub fn reload_state(state: &AppState, trail: &Trail) -> Option<wiring::ReloadState> {
    if let Some(session_id) = reload_session(state, trail) {
        return Some(wiring::ReloadState::session(session_id));
    }
    state.location.directory().map(wiring::ReloadState::home)
}

/// The sessions a child was opened from, innermost last. Escape walks back
/// one level at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trail {
    parents: Vec<String>,
}

impl Trail {
    /// Record `current` before opening `child`. Opening the shown session again
    /// adds nothing.
    pub fn enter(&mut self, current: Option<&str>, child: &str) {
        if let Some(current) = current
            && current != child
        {
            self.parents.push(current.to_string());
        }
    }

    /// The session escape returns to.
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

/// Inline display state that is not part of the core model.
#[derive(Debug, Clone, Default)]
struct View {
    popup: Option<Popup>,
    /// Escape closed the popup; editing opens it again.
    popup_dismissed: bool,
    /// The sessions escape returns to.
    trail: Trail,
    /// The `@` query the last file lookup was sent for.
    file_query: Option<String>,
    /// The agent identity the arrows moved to, even if the row has disappeared.
    agent_focus: Option<AgentFocus>,
    agent_scroll: Option<usize>,
}

#[derive(Debug, Clone)]
enum AgentFocus {
    Session(String),
    Task(String),
}

impl View {
    fn key_context(&self, state: &AppState, workflow: WorkflowInput) -> KeyContext {
        let mut context = key_context(state, self.popup.is_some(), workflow);
        context.child = !self.trail.is_empty();
        context.slash_popup = context.popup
            && self
                .popup
                .as_ref()
                .is_some_and(|popup| popup.kind != composer::PopupKind::Mention);
        context.agents = self.agent_focus.is_some() && context.draft_empty;
        context
    }

    fn focus_agent(&mut self, panel: &agents::AgentPanel, idx: Option<usize>) {
        self.agent_focus = idx.and_then(|idx| {
            let row = panel.agents.get(idx)?;
            if let Some(id) = &row.session_id {
                Some(AgentFocus::Session(id.clone()))
            } else {
                row.task_id.clone().map(AgentFocus::Task)
            }
        });
        self.agent_scroll = None;
    }

    fn agent_index(&self, panel: &agents::AgentPanel) -> Option<usize> {
        let focus = self.agent_focus.as_ref()?;
        panel.agents.iter().position(|row| match focus {
            AgentFocus::Session(id) => row.session_id.as_ref() == Some(id),
            AgentFocus::Task(id) => row.task_id.as_ref() == Some(id),
        })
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
            Action::OpenChild => Some(if self.agent_focus.is_some() {
                self.focused_agent_session(&agents::panel(state))
                    .map(str::to_owned)
            } else {
                transcript::newest_child(state)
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
pub struct Runtime {
    state: AppState,
    renderer: Renderer,
    terminal: TerminalSession,
    theme: Theme,
    client: Arc<Client>,
    location: Option<LocationQuery>,
    inbox: UnboundedReceiver<Msg>,
    inputs: UnboundedReceiver<Input>,
    effect_tx: UnboundedSender<Msg>,
    /// Mutating effects run one at a time, in the order the reducer emitted
    /// them, so two prompts reach the server inbox in submission order.
    ordered_tx: UnboundedSender<(Effect, Option<LocationQuery>)>,
    /// Coalesced reads in flight; true when another was asked for meanwhile.
    inflight: Arc<Mutex<HashMap<String, bool>>>,
    effects: Vec<Effect>,
    stats_task: Option<tokio::task::JoinHandle<()>>,
    stats_directory: Option<String>,
    stats_polled: Option<std::time::Instant>,
    keymap: KeyMap,
    keys: KeyState,
    guard: RequestGuard,
    guard_held: bool,
    hover: Option<(u16, u16)>,
    /// The fullscreen mouse selection, and whether the next frame copies it.
    selection: Option<crate::select::Selection>,
    copy_selection: bool,
    /// The copyable cells of the last fullscreen frame, and a press that
    /// landed on chrome, which only counts as a click.
    select_map: crate::select::Map,
    chrome_press: Option<(u16, u16)>,
    view: View,
    mode: ScreenMode,
    /// Transcript rows the last fullscreen frame showed, for paging.
    page_rows: usize,
    /// What a click on each transcript row of the last fullscreen frame
    /// toggles, from the screen row `click_top` down.
    click_rows: Vec<Option<Fold>>,
    click_top: u16,
    agent_hits: Vec<(u16, String)>,
    mouse_view: Option<layout::Viewport>,
    popup_area: Option<Rect>,
    breadcrumb_row: Option<u16>,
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
    /// Rewrite every retained block on the next draw (`ctrl+l`).
    reemit_all: bool,
    history_view: bool,
    /// The width of the last draw, used for request-zone scrolling.
    last_width: u16,
    /// The dialog body rows of the last draw, used for card scrolling.
    dialog_rows: usize,
    /// The terminal area the inline viewport was last anchored in.
    last_area: Rect,
    /// `terminal.title` from `[tui]`.
    terminal_title: bool,
    /// `session.thinking` from `[tui]`, applied to a session the first time
    /// it is shown unless the operator toggled it in this process.
    reasoning_default: bool,
    reasoning_touched: BTreeSet<String>,
    log: Logger,
    #[cfg(unix)]
    incident: crate::incident::Sampler,
    drafts: Option<crate::drafts::Drafts>,
    /// When the handshake arrived (the server is ready); cleared by the first
    /// frame, which logs the cold-start time.
    handshake_at: Option<std::time::Instant>,
    /// The launch arguments: a connect that finds no active session resumes
    /// the newest one only for `--continue`.
    launch: HandshakeArgs,
    /// `PLASMA_TUI_RELOAD_STATE`: where the active session is recorded for
    /// the CLI's relaunch after an installed replacement.
    reload_file: Option<std::path::PathBuf>,
    #[cfg_attr(not(unix), allow(dead_code))]
    handshake: Handshake,
    upgrade_tx: UnboundedSender<String>,
    upgrade_rx: UnboundedReceiver<String>,
}

impl Runtime {
    /// Read the handshake, connect, and build the running client.
    pub async fn start() -> Result<Self, String> {
        // A dumb terminal cannot host an inline viewport. Refuse before the
        // handshake, so the operator gets the plain message immediately.
        terminal::require_capable(&terminal::environment)?;
        let loaded = crate::config::load();
        let logger = Logger::init();
        if let Some(warning) = &loaded.warning {
            eprintln!("plasma-tui: {warning}; using defaults");
            logger.event(&format!("config warning: {warning}"));
        }
        let theme = Theme::from_config(loaded.config.theme.as_deref(), terminal::environment);
        let handshake = wiring::read_handshake()?;
        let handshake_at = std::time::Instant::now();
        // Version and endpoint problems are reported before the terminal is
        // touched, so a non-interactive launch still names both versions.
        handshake.endpoint()?;
        // The handshake consumed stdin. Terminal input needs the tty back before
        // the event source or the input thread can be created.
        terminal::attach_terminal()?;
        Self::with_handshake(handshake, handshake_at, theme, loaded.config, logger).await
    }

    async fn with_handshake(
        handshake: Handshake,
        handshake_at: std::time::Instant,
        theme: Theme,
        config: CliConfig,
        log: Logger,
    ) -> Result<Self, String> {
        let keymap = KeyMap::from_config(&config).map_err(|error| error.to_string())?;
        let Session { client, events } = wiring::connect(&handshake)?;
        let settings = crate::state::load_preferences().settings;
        let session_id =
            wiring::initial_session(&client, &handshake.args, handshake.initial_state.as_ref())
                .await
                .unwrap_or(None);
        let mode = handshake
            .args
            .screen
            .as_deref()
            .and_then(ScreenMode::parse)
            .or(settings.screen_mode())
            .or(config.terminal.screen)
            .unwrap_or_default();
        let theme = themed(theme, &settings);
        let terminal = TerminalSession::start_with(
            config.terminal.kitty_keyboard.unwrap_or(true),
            config.terminal.title.unwrap_or(false),
            mode,
        )
        .map_err(|error| format!("could not start the terminal: {error}"))?;
        // The terminal's hook restores first; this one writes the report and
        // prints the final line naming the log file.
        crate::logging::install_panic_hook(log.clone());
        log.event(&format!(
            "start {} built={} pid={} server={} session={}",
            wiring::version_line(),
            std::env::current_exe()
                .and_then(std::fs::metadata)
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |elapsed| elapsed.as_secs()),
            std::process::id(),
            handshake.endpoint().map_or_else(
                |_| "-".into(),
                |endpoint| endpoint.url().origin().ascii_serialization()
            ),
            session_id.as_deref().unwrap_or("-")
        ));

        let (inbox_tx, inbox) = tokio::sync::mpsc::unbounded_channel();
        let (input_tx, inputs) = tokio::sync::mpsc::unbounded_channel();
        spawn_input(input_tx);
        spawn_events(events, inbox_tx.clone(), log.clone());

        let ordered_tx = spawn_ordered(Arc::clone(&client), inbox_tx.clone());
        let (upgrade_tx, upgrade_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut state = AppState::default();
        state.composer.set_process(wiring::process_tag());
        state.workflow.set_thresholds(config.workflow.thresholds());
        update(&mut state, Msg::StateLoaded(crate::state::load()));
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
        let mut drafts = crate::state::path().and_then(|path| {
            match crate::drafts::Drafts::open(path.with_file_name("drafts")) {
                Ok(drafts) => drafts,
                Err(msg) => {
                    state.notice = Some(plasma_tui_core::Notice::error(msg));
                    None
                }
            }
        });
        let effects = drafts
            .as_mut()
            .map(|drafts| drafts.enter(&mut state))
            .unwrap_or_default();
        let mut renderer = Renderer::new(theme);
        renderer.set_clickable(mode == ScreenMode::Fullscreen);
        let runtime = Self {
            state,
            renderer,
            terminal,
            theme,
            client,
            location: None,
            inbox,
            inputs,
            ordered_tx,
            effect_tx: inbox_tx,
            inflight: Arc::default(),
            effects,
            stats_task: None,
            stats_directory: None,
            stats_polled: None,
            keymap,
            keys: KeyState::default(),
            guard: RequestGuard::default(),
            guard_held: false,
            hover: None,
            selection: None,
            copy_selection: false,
            select_map: crate::select::Map::default(),
            chrome_press: None,
            view: View::default(),
            mode,
            page_rows: 0,
            click_rows: Vec::new(),
            click_top: 0,
            agent_hits: Vec::new(),
            mouse_view: None,
            popup_area: None,
            breadcrumb_row: None,
            quit: false,
            dirty: true,
            drawn: tokio::time::Instant::now(),
            focused: true,
            caret: (true, tokio::time::Instant::now()),
            attention: false,
            tail_rows: (0, 0),
            emitted: None,
            reemit_all: false,
            history_view: false,
            last_width: 80,
            dialog_rows: OVERLAY_BODY_ROWS,
            last_area: Rect::default(),
            terminal_title: config.terminal.title.unwrap_or(false),
            reasoning_default,
            reasoning_touched: BTreeSet::new(),
            log,
            #[cfg(unix)]
            incident: crate::incident::Sampler::new(),
            drafts,
            handshake_at: Some(handshake_at),
            launch: handshake.args.clone(),
            reload_file: std::env::var_os(wiring::RELOAD_STATE_ENV).map(std::path::PathBuf::from),
            handshake,
            upgrade_tx,
            upgrade_rx,
        };
        // The launch session is recorded before any switch: the CLI may stop
        // this client before the operator does anything.
        runtime.record_reload_state();
        Ok(runtime)
    }

    fn check_server_version(&self) {
        let client = Arc::clone(&self.client);
        let tx = self.upgrade_tx.clone();
        tokio::spawn(async move {
            if let Ok(info) = client.server_info().await
                && info.version != wiring::CLIENT_VERSION
            {
                let _ = tx.send(info.version);
            }
        });
    }

    fn on_server_upgrade(&mut self, version: &str) {
        let notice = format!("server upgraded to {version}; restart plasma");
        self.log
            .event(&format!("server version {version} differs from client"));
        let tried = std::env::var(wiring::UPGRADED_ENV).is_ok_and(|v| v == version);
        #[cfg(unix)]
        let state = reload_state(&self.state, &self.view.trail);
        #[cfg(not(unix))]
        let _ = tried;
        #[cfg(unix)]
        if !tried {
            if let Some(drafts) = &mut self.drafts {
                drafts.flush(&mut self.state);
            }
            self.record_reload_state();
            self.terminal.restore();
            let err = wiring::reexec(&self.handshake, version, state.as_ref()).err();
            self.log.event(&format!(
                "re-exec failed: {}",
                err.as_deref().unwrap_or("unknown")
            ));
            eprintln!("plasma-tui: {notice}");
            self.quit = true;
            return;
        }
        self.state.notice = Some(plasma_tui_core::Notice::error(notice));
        self.state.notice_until = None;
        self.dirty = true;
    }

    fn record_reload_state(&self) {
        let Some(path) = &self.reload_file else {
            return;
        };
        let state = reload_state(&self.state, &self.view.trail);
        if let Err(error) = wiring::write_reload_state(path, state.as_ref()) {
            self.log
                .event(&format!("reload state not written: {error}"));
        }
    }

    /// Run until the operator quits.
    pub async fn run(mut self) -> Result<(), String> {
        terminal::record_tmux_session(self.state.active_session());
        #[cfg(unix)]
        self.incident.publish(&self.state);
        let mut next_tick = tokio::time::Instant::now() + TICK;
        loop {
            // A stream message only marks the screen dirty; the next input or
            // tick draws it, so a burst of deltas costs one frame.
            let (frame, ticked) = tokio::select! {
                Some(input) = self.inputs.recv() => {
                    self.on_input(input);
                    self.watch_request();
                    if !self.caret.0 {
                        self.dirty = true;
                    }
                    self.caret = (true, tokio::time::Instant::now());
                    (true, None)
                }
                Some(version) = self.upgrade_rx.recv() => {
                    self.on_server_upgrade(&version);
                    (true, None)
                }
                Some(msg) = self.inbox.recv() => {
                    self.on_message(msg);
                    self.watch_request();
                    (draw_wait(self.drawn.elapsed()).is_zero(), None)
                }
                () = tokio::time::sleep_until(next_tick) => (true, Some(self.on_tick())),
                () = tokio::time::sleep_until(self.caret.1 + BLINK), if self.focused => {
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
                next_tick = now + tick_period(redraws);
            } else if self.dirty && !frame {
                next_tick = next_tick.min(now + draw_wait(now.duration_since(self.drawn)));
            }
            if let Some(drafts) = &mut self.drafts
                && drafts.checkpoint(&mut self.state, now.into_std())
            {
                self.dirty = true;
            }
            self.spawn_effects();
            if self.dirty && frame {
                self.draw()
                    .map_err(|error| format!("render failed: {error}"))?;
                self.dirty = false;
                self.drawn = tokio::time::Instant::now();
                self.effects
                    .extend(
                        self.renderer
                            .take_diagrams()
                            .into_iter()
                            .map(|(source, width)| Effect::RenderMermaid {
                                source,
                                width,
                                ascii: self.theme.glyph_tier() == crate::theme::GlyphTier::Ascii,
                            }),
                    );
                self.spawn_effects();
                if let Some(at) = self.handshake_at.take() {
                    self.log.event(&format!(
                        "interactive {}ms after handshake",
                        at.elapsed().as_millis()
                    ));
                }
            }
            if self.quit {
                break;
            }
        }
        if let Some(drafts) = &mut self.drafts {
            drafts.flush(&mut self.state);
        }
        update(&mut self.state, Msg::Shutdown);
        if let Some(task) = self.stats_task.take() {
            task.abort();
        }
        self.terminal.restore();
        // A stop signal is a relaunch or a kill, not the operator leaving.
        if !terminal::stop_requested()
            && let Some(session_id) = self.resumable_session()
        {
            let color = std::io::stdout().is_terminal()
                && self.theme.color_tier() != ColorTier::Mono
                && std::env::var("TERM").is_ok_and(|t| t != "dumb");
            println!("{}", wiring::resume_line(&session_id, color));
        }
        Ok(())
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
        if !matches!(input, Input::Mouse(..) | Input::Focus(_)) && self.selection.take().is_some() {
            self.dirty = true;
        }
        match input {
            Input::Mouse(press, column, row) => {
                match press {
                    Press::Move => {
                        if self.hover == Some((column, row)) {
                            return;
                        }
                        self.hover = Some((column, row));
                    }
                    Press::Down => {
                        self.hover = None;
                        self.chrome_press = None;
                        match crate::select::Selection::start(&self.select_map, column, row) {
                            Some(selection) => self.selection = Some(selection),
                            None => self.chrome_press = Some((column, row)),
                        }
                    }
                    Press::Drag | Press::Up => {
                        if press == Press::Up {
                            self.hover = Some((column, row));
                        }
                        if self.chrome_press.is_none()
                            && let Some(selection) = &mut self.selection
                        {
                            selection.drag(&self.select_map, column, row);
                        }
                    }
                }
                if press == Press::Up {
                    // A click selects nothing and toggles the item under it;
                    // a drag copies on the next frame. A gesture that began
                    // on chrome is only ever a click.
                    if let Some(origin) = self.chrome_press.take() {
                        if origin == (column, row) {
                            self.click(column, row);
                        }
                    } else if self.selection.is_some_and(|selection| selection.is_empty()) {
                        self.selection = None;
                        self.click(column, row);
                    } else if self.selection.is_some() {
                        self.copy_selection = true;
                    }
                }
                self.dirty = true;
            }
            Input::Key(key) => {
                self.guard_held =
                    key.kind == KeyEventKind::Press && self.guard.holds(Instant::now());
                let context = if self.history_view {
                    KeyContext::idle()
                } else {
                    self.context()
                };
                let action = self.keys.dispatch(key, &self.keymap, &context);
                if self.last_width >= 20
                    && !self.history_view
                    && !context.popup
                    && action == Some(Action::Insert('\t'))
                    && self.state.prompt_suggestion().is_some()
                    && (self.view.agent_focus.is_none()
                        || self.view.agent_index(&agents::panel(&self.state)).is_none())
                {
                    self.view.agent_focus = None;
                    self.send(Msg::AcceptPromptSuggestion);
                    return;
                }
                if let Some(action) = action {
                    self.apply(action);
                }
            }
            Input::Paste(text) => self.paste(&text),
            Input::Wheel(delta, column, row) => self.wheel(delta, column, row),
            Input::Resize => {
                self.hover = None;
                self.keys.cancel();
                self.dirty = true;
            }
            Input::Focus(focused) => {
                self.focused = focused;
                if !focused {
                    self.hover = None;
                }
                if focused {
                    self.write_title(false);
                }
                self.dirty = true;
            }
        }
    }

    fn context(&self) -> KeyContext {
        KeyContext {
            guard: self.guard_held,
            ..self.view.key_context(&self.state, self.workflow_input())
        }
    }

    fn watch_request(&mut self) {
        self.guard.watch(request_head(&self.state), Instant::now());
    }

    fn workflow_input(&self) -> WorkflowInput {
        match self.state.overlays.top() {
            Some(Overlay::Approvals) => WorkflowInput::Approvals,
            Some(Overlay::Workflows) => match self.state.workflow.dialog() {
                Some(WorkflowDialog::Approval(_)) => WorkflowInput::Approval,
                Some(WorkflowDialog::Save(_)) => WorkflowInput::Save,
                None => match self.state.workflow.view().map(|view| view.level) {
                    Some(plasma_tui_core::WorkflowLevel::Agent) => WorkflowInput::Detail,
                    Some(_) => WorkflowInput::Progress,
                    None => WorkflowInput::List,
                },
            },
            _ => WorkflowInput::None,
        }
    }

    fn paste(&mut self, text: &str) {
        if self.history_view {
            return;
        }
        let text = prepare_paste(text);
        if text.is_empty() {
            return;
        }
        let context = self.context();
        if context.permission {
            return;
        }
        if context.form {
            if let Some(form) = self.form_id() {
                for value in text.chars().filter(|value| *value != '\n') {
                    self.state.requests.insert_form(&form, value);
                }
                self.dirty = true;
            }
            return;
        }
        if context.workflow == WorkflowInput::Save {
            for value in text.chars().filter(|value| *value != '\n') {
                self.send(Msg::WorkflowSaveName { value });
            }
            return;
        }
        if context.overlay {
            for value in text.chars().filter(|value| *value != '\n') {
                self.filter_push(value);
            }
            return;
        }
        self.view.agent_focus = None;
        self.state.home_sel = None;
        self.state.home_on = false;
        self.state.composer.paste(&text);
        self.view.popup_dismissed = false;
        self.refresh_popup();
        self.dirty = true;
    }

    fn apply(&mut self, action: Action) {
        if self.history_view {
            match action {
                Action::Back | Action::Quit => {
                    self.history_view = false;
                    self.send(Msg::FollowTranscript);
                }
                Action::TranscriptPageUp => self.scroll_transcript(-page(self.page_rows)),
                Action::TranscriptPageDown => self.scroll_transcript(page(self.page_rows)),
                Action::ToggleReasoning => {
                    if let Some(session_id) = self.state.active_session().map(str::to_string) {
                        self.reasoning_touched.insert(session_id);
                    }
                    self.send(Msg::ToggleReasoning);
                }
                _ => {}
            }
            return;
        }
        if self.view.agent_focus.is_some() && !self.state.overlays.is_empty() {
            self.view.agent_focus = None;
        }
        if self.view.agent_focus.is_some() && !self.context().form && !self.context().permission {
            match action {
                Action::Up => {
                    self.move_agent(-1);
                    return;
                }
                Action::Down => {
                    self.move_agent(1);
                    return;
                }
                Action::Submit => {
                    let panel = agents::panel(&self.state);
                    if let Some(session_id) = self.view.focused_agent_session(&panel) {
                        self.open_session(session_id.to_owned());
                    }
                    return;
                }
                _ => {}
            }
        }
        match action {
            Action::Quit => self.quit = true,
            Action::Interrupt => self.send(Msg::Interrupt),
            Action::Background => self.send(Msg::Background),
            Action::ClearDraft => {
                self.state.composer.clear_draft();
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
            Action::Newline => {
                self.view.agent_focus = None;
                self.state.composer.editor_mut().insert_newline();
                self.view.popup_dismissed = false;
                self.refresh_popup();
                self.dirty = true;
            }
            Action::ToggleReasoning => {
                if let Some(session_id) = self.state.active_session().map(str::to_string) {
                    self.reasoning_touched.insert(session_id);
                }
                self.send(Msg::ToggleReasoning);
                // Reasoning that finished while hidden is history: it is never
                // written below newer output. Only reasoning from now on shows.
                self.renderer
                    .mark_committed(&transcript::revealed_reasoning(&self.state));
            }
            Action::TranscriptPageUp => {
                self.scroll_transcript(-page(self.page_rows));
            }
            Action::TranscriptPageDown => {
                self.scroll_transcript(page(self.page_rows));
            }
            Action::Reemit => {
                let _ = self.terminal.clear_scrollback();
                self.renderer.reset();
                self.emitted = None;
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
                    toggle_expand_all(
                        &mut self.renderer,
                        &mut self.state,
                        now,
                        self.last_width,
                        self.page_rows,
                        self.theme,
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
                self.state.composer.editor_mut().toggle_shell();
                self.dirty = true;
            }
            Action::OpenAgents => self.push(Overlay::Agents),
            Action::OpenSessions => self.push(Overlay::Sessions),
            Action::OpenModels => self.push(Overlay::Models),
            Action::OpenPalette => self.push(Overlay::Palette),
            Action::OpenWorkflows => self.push(Overlay::Workflows),
            Action::OpenHelp => self.push(Overlay::Help),
            Action::StopAgent => {
                let panel = agents::panel(&self.state);
                let row = self
                    .view
                    .agent_index(&panel)
                    .and_then(|idx| panel.agents.get(idx));
                self.send(Msg::AskStop {
                    tasks: row
                        .and_then(agents::AgentRow::stoppable)
                        .map(|id| vec![id.to_owned()])
                        .unwrap_or_default(),
                    label: row.map(|row| row.name.clone()).unwrap_or_default(),
                });
            }
            Action::StopAgents => {
                let tasks: Vec<String> = agents::panel(&self.state)
                    .agents
                    .iter()
                    .filter_map(|row| row.stoppable().map(str::to_owned))
                    .collect();
                let label = match tasks.len() {
                    1 => "1 subagent".to_owned(),
                    n => format!("{n} subagents"),
                };
                self.send(Msg::AskStop { tasks, label });
            }
            Action::StopAnswer(yes) => self.send(Msg::AnswerStop { yes }),
            Action::Back => {
                if self.view.popup.take().is_some() || self.view.agent_focus.take().is_some() {
                    self.dirty = true;
                    return;
                }
                if !self.state.overlays.is_empty() {
                    self.send(Msg::PopOverlay);
                    return;
                }
                if let Some(parent) = self.view.trail.back() {
                    self.switch_session(parent);
                }
            }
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
            Action::Left => self.edit(|editor| editor.move_left()),
            Action::Right => self.edit(|editor| editor.move_right()),
            Action::Home => self.edit(|editor| editor.move_home()),
            Action::End => {
                self.edit(|editor| editor.move_end());
                if !self.state.scroll.following() {
                    self.send(Msg::FollowTranscript);
                }
            }
            Action::SelectLeft => self.edit(|editor| editor.select_left()),
            Action::SelectRight => self.edit(|editor| editor.select_right()),
            Action::SelectUp => self.edit(|editor| editor.select_up()),
            Action::SelectDown => self.edit(|editor| editor.select_down()),
            Action::SelectHome => self.edit(|editor| editor.select_home()),
            Action::SelectEnd => self.edit(|editor| editor.select_end()),
            Action::SelectAll => self.edit(|editor| editor.select_all()),
            Action::DeleteBackward => self.delete_backward(),
            Action::DeleteForward => self.edit(|editor| editor.delete_forward()),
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
            Action::RequestAllowOnce => {
                self.answer_permission(plasma_protocol::PermissionReply::Once)
            }
            Action::RequestAllowAlways => {
                self.answer_permission(plasma_protocol::PermissionReply::Always)
            }
            Action::RequestReject => {
                self.answer_permission(plasma_protocol::PermissionReply::Reject)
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
                // The runtime owns these drill-downs so Escape returns to the parent.
                if let Some(target) = self.view.agent_open_target(&self.state, &action) {
                    if let Some(session_id) = target {
                        self.open_session(session_id);
                    }
                    return;
                }
                // Any list that opens a session — the stems list or the
                // sessions list, where a stem's run also appears — is a
                // drill-down, so escape comes back to the page left behind.
                let prev = self.state.active_session().map(str::to_owned);
                self.send(Msg::OverlayAccept);
                if let Some(cur) = self.state.active_session().map(str::to_owned)
                    && prev.as_deref() != Some(cur.as_str())
                {
                    self.view.trail.enter(prev.as_deref(), &cur);
                }
            }
            Action::Sideways(delta) => self.send(Msg::OverlaySideways { delta }),
            Action::OverlayScope => self.send(Msg::SessionsScope),
            Action::HistoryPrevious => self.edit(|editor| editor.history_previous()),
            Action::HistoryNext => self.edit(|editor| editor.history_next()),
            Action::WorkflowUp => self.send(Msg::WorkflowMove { delta: -1 }),
            Action::WorkflowDown => self.send(Msg::WorkflowMove { delta: 1 }),
            Action::WorkflowPageUp => self.send(Msg::WorkflowMove { delta: -5 }),
            Action::WorkflowPageDown => self.send(Msg::WorkflowMove { delta: 5 }),
            Action::WorkflowScroll(delta) => {
                let max = crate::workflow::scroll_limit(
                    &self.state,
                    self.last_width.saturating_sub(layout::COMPOSER_INSET),
                    self.dialog_rows,
                    self.theme,
                );
                self.send(Msg::WorkflowScroll { delta, max });
            }
            Action::WorkflowDrill => self.send(Msg::WorkflowDrill),
            Action::WorkflowBack => self.send(Msg::WorkflowBack),
            Action::WorkflowClose => self.send(Msg::WorkflowClose),
            Action::WorkflowPause => self.send(Msg::WorkflowPause),
            Action::WorkflowStop => self.workflow_stop(),
            Action::WorkflowRestart => self.send(Msg::WorkflowRestart),
            Action::WorkflowSave => self.send(Msg::WorkflowSaveOpen),
            Action::WorkflowFilter => self.send(Msg::WorkflowCycleFilter),
            Action::WorkflowApprovals => self.push(Overlay::Approvals),
            Action::WorkflowRevoke => self.workflow_revoke(),
            Action::WorkflowApproveOnce => self.send(Msg::WorkflowApproval {
                decision: ApprovalDecision::Once,
            }),
            Action::WorkflowApproveAlways => self.send(Msg::WorkflowApproval {
                decision: ApprovalDecision::Always,
            }),
            Action::WorkflowApproveDeny => self.send(Msg::WorkflowApproval {
                decision: ApprovalDecision::Deny,
            }),
            Action::WorkflowToggleScope => self.send(Msg::WorkflowSaveScope),
            Action::WorkflowSubmitSave => self.send(Msg::WorkflowSaveSubmit),
        }
    }

    /// Stop acts on the selected run: the list row, or the run in view.
    fn workflow_stop(&mut self) {
        if self.state.overlays.top() == Some(Overlay::Workflows)
            && self.state.workflow.view().is_none()
        {
            let Some(surface) = self.state.overlays.top_surface() else {
                return;
            };
            let Some(row) = surface_rows(&self.state, surface)
                .items()
                .get(surface.selected())
                .filter(|row| row.kind == plasma_tui_core::RowKind::Item)
                .map(|row| row.id.clone())
            else {
                return;
            };
            self.send(Msg::WorkflowStop { run_id: Some(row) });
            return;
        }
        self.send(Msg::WorkflowStop { run_id: None });
    }

    fn workflow_revoke(&mut self) {
        let Some(surface) = self.state.overlays.top_surface() else {
            return;
        };
        let workflow = surface_rows(&self.state, surface)
            .items()
            .get(surface.selected())
            .map(|row| row.id.clone());
        if let Some(workflow) = workflow {
            self.send(Msg::WorkflowRevoke { workflow });
        }
    }

    fn edit(&mut self, apply: impl FnOnce(&mut plasma_tui_core::Editor)) {
        apply(self.state.composer.editor_mut());
        self.view.agent_focus = None;
        self.view.popup_dismissed = false;
        self.refresh_popup();
        self.dirty = true;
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
        if context.workflow == WorkflowInput::Save {
            self.send(Msg::WorkflowSaveName { value });
            return;
        }
        if context.overlay {
            if value == 'r' && self.state.overlays.top() == Some(Overlay::Sessions) {
                self.send(Msg::OverlayKey { key: value });
            } else {
                self.filter_push(value);
            }
            return;
        }
        self.state.home_sel = None;
        self.state.home_on = false;
        self.state.composer.editor_mut().insert_char(value);
        self.view.popup_dismissed = false;
        self.refresh_popup();
        self.dirty = true;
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
        if context.workflow == WorkflowInput::Save {
            self.send(Msg::WorkflowSaveBackspace);
            return;
        }
        if context.overlay {
            self.filter_pop();
            return;
        }
        self.state.composer.editor_mut().delete_backward();
        self.view.popup_dismissed = false;
        self.refresh_popup();
        self.dirty = true;
    }

    fn filter_push(&mut self, value: char) {
        use plasma_tui_core::Overlay;
        match self.state.overlays.top() {
            Some(Overlay::Inspect) => {
                if value == 'r' {
                    self.send(Msg::InspectRefresh);
                }
                return;
            }
            Some(Overlay::Form) => return self.send(Msg::FormInsert { value }),
            Some(
                Overlay::Mcp
                | Overlay::Aclp
                | Overlay::Stems
                | Overlay::Import
                | Overlay::Questions,
            ) => {
                return self.send(Msg::OverlayKey { key: value });
            }
            _ => {}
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
            Some(
                plasma_tui_core::Overlay::Mcp
                | plasma_tui_core::Overlay::Aclp
                | plasma_tui_core::Overlay::Stems
                | plasma_tui_core::Overlay::Import
                | plasma_tui_core::Overlay::Questions,
            ) => return,
            _ => {}
        }
        let mut filter = self
            .state
            .overlays
            .top_surface()
            .map_or(String::new(), |surface| surface.filter().to_string());
        filter.pop();
        self.send(Msg::OverlayFilter { filter });
    }

    fn move_row(&mut self, delta: isize) {
        if !self.state.overlays.is_empty() {
            self.send(Msg::OverlayMove { delta });
            return;
        }
        // Down from an empty draft moves focus into the agents.
        let panel = agents::panel(&self.state);
        let focus = if delta > 0 && panel.agents.len() > 1 && self.state.composer.draft().is_empty()
        {
            Some(agents::window(&panel, None, self.view.agent_scroll).start)
        } else if delta < 0 {
            return self.edit(|editor| editor.move_up_or_history());
        } else {
            return self.edit(|editor| editor.move_down_or_history());
        };
        self.view.focus_agent(&panel, focus);
        self.dirty = true;
    }

    fn wheel(&mut self, delta: isize, column: u16, row: u16) {
        if self.mode != ScreenMode::Fullscreen {
            return;
        }
        let Some(view) = self.mouse_view else {
            return;
        };
        match wheel_target(view, self.popup_area, column, row) {
            Some(WheelTarget::Transcript) => self.scroll_transcript(delta),
            Some(WheelTarget::Agents) => {
                let panel = agents::panel(&self.state);
                let shown = agents::window(
                    &panel,
                    self.view.agent_index(&panel),
                    self.view.agent_scroll,
                );
                self.view.agent_scroll = Some(shown.start.saturating_add_signed(delta));
                self.dirty = true;
            }
            Some(WheelTarget::Request) => self.scroll(delta.signum()),
            Some(WheelTarget::Prompt) => match self.workflow_input() {
                WorkflowInput::Progress => self.send(Msg::WorkflowMove {
                    delta: delta.signum(),
                }),
                WorkflowInput::Detail | WorkflowInput::Approval => {
                    self.apply(Action::WorkflowScroll(delta));
                }
                WorkflowInput::Save => {}
                _ => self.scroll(delta.signum()),
            },
            Some(WheelTarget::Popup) => {
                self.apply(if delta < 0 {
                    Action::PopupPrevious
                } else {
                    Action::PopupNext
                });
            }
            None => {}
        }
    }

    fn scroll(&mut self, delta: isize) {
        if self.state.overlays.top() == Some(Overlay::Search) {
            self.send(Msg::SearchScroll { delta });
            return;
        }
        if self.state.overlays.top() == Some(Overlay::Inspect) {
            self.send(Msg::InspectScroll { delta });
            return;
        }
        if !self.state.overlays.is_empty() {
            self.send(Msg::OverlayMove { delta });
            return;
        }
        if self.form_id().is_some() {
            self.focus_form(delta);
            return;
        }
        if self
            .state
            .requests
            .permission_in(&self.state.request_scope())
            .is_some()
        {
            let total = self.request_rows();
            self.send(Msg::ScrollRequests {
                delta,
                total_rows: total,
            });
        }
    }

    /// Toggle the tool call, run or subagent drawn on screen `row`. Only the
    /// fullscreen view captures the mouse; a completion popup covers the
    /// transcript rows under it.
    fn click(&mut self, column: u16, row: u16) {
        if self.mode != ScreenMode::Fullscreen
            || self.view.popup.is_some()
            || !self.state.overlays.is_empty()
        {
            return;
        }
        if column >= self.last_width {
            return;
        }
        if self
            .mouse_view
            .is_some_and(|view| view.prompt.contains((column, row).into()))
        {
            self.view.agent_focus = None;
            self.dirty = true;
            return;
        }
        if let Some(message) = goal_click(&self.state, self.mode, self.mouse_view, column, row) {
            self.send(message);
            return;
        }
        if self
            .latest_hit()
            .is_some_and(|area| area.contains((column, row).into()))
        {
            self.send(Msg::FollowTranscript);
            return;
        }
        if let Some((_, session)) = self.agent_hits.iter().find(|(y, _)| *y == row) {
            self.open_session(session.clone());
            return;
        }
        if self.breadcrumb_row == Some(row) {
            if let Some(parent) = self.view.trail.back() {
                self.switch_session(parent);
            }
            return;
        }
        let Some(fold) = row
            .checked_sub(self.click_top)
            .and_then(|index| self.click_rows.get(usize::from(index)))
            .cloned()
            .flatten()
        else {
            return;
        };
        if let Fold::Call(id) = &fold
            && let Some(run_id) = transcript::workflow_run_of_call(&self.state, id)
        {
            self.push(Overlay::Workflows);
            self.send(Msg::WorkflowOpen { run_id });
            return;
        }
        let now = self.state.connection.now();
        toggle_fold(
            &mut self.renderer,
            &mut self.state,
            fold,
            now,
            self.last_width,
            self.page_rows,
            self.theme,
        );
        self.dirty = true;
    }

    fn scroll_transcript(&mut self, delta: isize) {
        if self.mode == ScreenMode::Inline && !self.history_view {
            if delta >= 0 || self.state.active_session().is_none() {
                return;
            }
            self.history_view = true;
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

    fn request_rows(&self) -> usize {
        overlays::request_zone(
            &self.state.requests,
            &self.state.request_scope(),
            self.last_width.saturating_sub(layout::COMPOSER_INSET),
            self.theme,
        )
        .len()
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

    fn answer_permission(&mut self, decision: plasma_protocol::PermissionReply) {
        let Some(request_id) = self
            .state
            .requests
            .permission_in(&self.state.request_scope())
            .map(|request| request.id.clone())
        else {
            return;
        };
        self.send(Msg::ReplyPermission {
            request_id,
            decision,
        });
        self.state.requests.reset_scroll();
    }

    fn push(&mut self, overlay: Overlay) {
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
        let panel = agents::panel(&self.state);
        let focus = self
            .view
            .agent_index(&panel)
            .map(|idx| idx.saturating_add_signed(delta).min(panel.agents.len() - 1))
            .or_else(|| {
                (delta > 0 && panel.agents.len() > 1)
                    .then(|| agents::window(&panel, None, self.view.agent_scroll).start)
            });
        self.view.focus_agent(&panel, focus);
        self.dirty = true;
    }

    fn open_session(&mut self, session_id: String) {
        self.view
            .trail
            .enter(self.state.active_session(), &session_id);
        self.switch_session(session_id.clone());
        self.view.popup = None;
        self.view.popup_dismissed = true;
        let panel = agents::panel(&self.state);
        let idx = panel
            .agents
            .iter()
            .position(|agent| agent.session_id.as_deref() == Some(session_id.as_str()));
        self.view.focus_agent(&panel, idx);
    }

    fn switch_session(&mut self, session_id: String) {
        self.view.popup_dismissed = false;
        self.send(Msg::SelectSession { session_id });
    }

    /// Apply one reducer message and react to the transitions it implies.
    /// Sessions, request queues and the title marker all move through here, so
    /// an overlay selection behaves exactly like a direct switch.
    fn reduce(&mut self, msg: Msg) -> Vec<Effect> {
        #[cfg(unix)]
        self.incident.observe(&self.state, &msg);
        let pending_before = pending(&self.state);
        let active_before = self.state.active_session().map(str::to_string);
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
        let before = (self.drafts.is_some() && matches!(&msg, Msg::SubmitPrompt))
            .then(|| self.state.composer.snapshot());
        let receipt = match &msg {
            Msg::Event(event) if event.event_type == "session.input.updated" => {
                event.decode_data().ok().map(Msg::InputReceiptLoaded)
            }
            _ => None,
        };
        if let Some(drafts) = &mut self.drafts {
            drafts.acknowledge(&mut self.state, receipt.as_ref().unwrap_or(&msg));
        }
        let had_invalid_payload = self.state.connection.invalid_known_payload();
        let mut effects = update_preserving_agent_selection(&mut self.state, msg);
        if !had_invalid_payload && self.state.connection.invalid_known_payload() {
            self.log
                .event("event stream loss: reason=invalid_known_payload");
        }
        if let Some(drafts) = &mut self.drafts {
            for effect in &effects {
                drafts.stage(&mut self.state, effect, before.as_ref());
            }
        }
        if effects
            .iter()
            .any(|effect| matches!(effect, Effect::RecoverDraft))
        {
            effects.retain(|effect| !matches!(effect, Effect::RecoverDraft));
            let recovered = self
                .drafts
                .as_mut()
                .ok_or("saved drafts are unavailable")
                .and_then(|drafts| drafts.recover(&mut self.state));
            match recovered {
                Ok(next) => effects.extend(next),
                Err(msg) => self.state.notice = Some(plasma_tui_core::Notice::error(msg)),
            }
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
        if active_after != active_before {
            self.view.agent_focus = None;
            self.view.agent_scroll = None;
            if active_after.is_none() {
                self.view.trail = Trail::default();
            }
            #[cfg(unix)]
            self.incident.reset_cursor();
            if let Some(drafts) = &mut self.drafts {
                drafts.flush(&mut self.state);
                effects.extend(drafts.enter(&mut self.state));
            }
            terminal::record_tmux_session(active_after.as_deref());
            self.history_view = false;
            self.state.history_prepended = false;
            self.renderer.reset();
            self.emitted = None;
            self.reemit_all = false;
            self.view.popup = None;
            self.record_reload_state();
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
        if let Msg::MermaidRendered {
            source,
            width,
            diagram,
        } = msg
        {
            self.renderer.insert_diagram(source, width, diagram);
            self.dirty = true;
            return;
        }
        let location_loaded = matches!(&msg, Msg::LocationLoaded(_));
        if let Msg::Event(event) = &msg {
            self.log.session_event(event);
        }
        if matches!(
            &msg,
            Msg::Connection {
                status: ConnectionStatus::Connected,
                ..
            }
        ) {
            if self.location.is_none() {
                self.effects.push(Effect::FetchLocation);
                self.effects.push(Effect::FetchConfig);
            } else {
                self.start_catalog();
            }
            self.check_server_version();
            let args = self.launch.clone();
            self.launch.continue_session = false;
            if args.continue_session && self.state.active_session().is_none() {
                let client = Arc::clone(&self.client);
                let tx = self.effect_tx.clone();
                tokio::spawn(async move {
                    if let Ok(Some(session_id)) =
                        wiring::initial_session(&client, &args, None).await
                    {
                        let _ = tx.send(Msg::SelectSession { session_id });
                    }
                });
            }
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
            self.record_reload_state();
        }
        self.refresh_popup();
        self.dirty = true;
    }

    /// Start every catalogue read that has not completed. A reconnect retries
    /// the ones that failed while the stream was down.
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
        if !self.state.catalog.references.loaded {
            self.state.catalog.references.begin();
            self.effects.push(Effect::FetchReferences);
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
        #[cfg(unix)]
        self.incident.publish(&self.state);
        let had_stats = self.state.system_stats.is_some();
        let notice_before = self.state.displayed_notice().cloned();
        let retry = self.state.retry_notice().cloned();
        let effects = self.reduce(Msg::Tick { now });
        self.dirty |= retry.as_ref() != self.state.retry_notice();
        self.effects.extend(effects);
        self.dirty |= had_stats != self.state.system_stats.is_some()
            || notice_before.as_ref() != self.state.displayed_notice();
        self.poll_system_stats();
        let redraws = tick_redraws(&self.state);
        if redraws {
            self.dirty = true;
        }
        redraws
    }

    fn poll_system_stats(&mut self) {
        let Some(directory) = self.state.location.directory().map(str::to_string) else {
            return;
        };
        let changed = self.stats_directory.as_ref() != Some(&directory);
        if changed {
            if let Some(task) = self.stats_task.take() {
                task.abort();
            }
        } else if self
            .stats_task
            .as_ref()
            .is_some_and(|task| !task.is_finished())
            || self
                .stats_polled
                .is_some_and(|at| at.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        self.stats_directory = Some(directory.clone());
        self.stats_polled = Some(std::time::Instant::now());
        let tx = self.effect_tx.clone();
        self.stats_task = Some(tokio::spawn(async move {
            let stats = crate::system_stats::sample(std::path::Path::new(&directory)).await;
            let _ = tx.send(Msg::SystemStatsLoaded {
                directory,
                stats,
                sampled_at: now_ms(),
            });
        }));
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
                Effect::CopyText { text } => {
                    let (text, error) = match terminal::copy_to_clipboard(&text) {
                        Ok(written) => (
                            format!("command {}", terminal::clipboard_notice(written)),
                            false,
                        ),
                        Err(err) => (format!("copy failed: {err}"), true),
                    };
                    self.send(Msg::Notice { text, error });
                    continue;
                }
                Effect::CopyTranscript => {
                    let lines = transcript::plain_text(
                        &self.state,
                        self.state.settings.compact_tools(),
                        self.state.connection.now(),
                    );
                    let mut text = lines.join("\n");
                    text.push('\n');
                    let (text, error) = match terminal::copy_to_clipboard(&text) {
                        Ok(_) => {
                            terminal::copy_to_platform_clipboard(text);
                            (format!("copied {} lines", lines.len()), false)
                        }
                        Err(err) => (format!("copy failed: {err}"), true),
                    };
                    self.send(Msg::Notice { text, error });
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
        // Entering a screen probes the keyboard and, inline, reads the cursor
        // position; the input thread must not consume those replies.
        let guard = terminal::lock_io();
        self.terminal.restore();
        let started = TerminalSession::start_with(setup.keyboard_enhancement, setup.title, next)
            .or_else(|error| {
                self.log
                    .event(&format!("could not enter {next:?}: {error}"));
                TerminalSession::start_with(setup.keyboard_enhancement, setup.title, self.mode)
            });
        match started {
            Ok(session) => {
                if session.mode() == next {
                    self.mode = next;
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
        self.renderer
            .set_clickable(self.mode == ScreenMode::Fullscreen);
        self.click_rows.clear();
        self.hover = None;
        self.emitted = None;
        self.last_area = Rect::default();
        self.state.scroll.follow();
        self.state.screen = self.mode;
        self.dirty = true;
    }

    /// Clear the terminal and its scrollback for `/clear`.
    fn clear_screen(&mut self) {
        let _ = self.terminal.clear_scrollback();
        self.renderer.reset();
        self.emitted = None;
        self.dirty = true;
    }

    /// Apply stored settings that take effect without a restart: the theme
    /// and the reasoning default for sessions opened from now on.
    fn apply_settings(&mut self, settings: &plasma_tui_core::Settings) {
        let theme = themed(self.theme, settings);
        if theme != self.theme {
            self.theme = theme;
            self.renderer.set_theme(theme);
        }
        if let Some(thinking) = settings.thinking {
            self.reasoning_default = thinking;
        }
        self.dirty = true;
    }

    fn draw(&mut self) -> io::Result<()> {
        // A cursor-position query (resize, inline insert) and the input thread's
        // key read share crossterm's parser; only one may run at a time.
        let _guard = terminal::lock_io();
        self.terminal.begin_frame();
        let drawn = match self.mode {
            ScreenMode::Fullscreen => self.draw_fullscreen(),
            ScreenMode::Inline => self.draw_inline(),
        };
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

    fn draw_fullscreen(&mut self) -> io::Result<()> {
        self.renderer
            .set_compact(self.state.settings.compact_tools());
        let size = self.terminal.terminal_mut().size()?;
        let width = size.width;
        self.last_width = width;
        self.dialog_rows = dialog_body(size.height);
        let now = self.state.connection.now();
        let (mut screen, prompt) = self.screen(Vec::new(), width, size.height);

        let area = Rect::new(0, 0, width, size.height);
        let view = layout::viewport_with_pending(
            area,
            u16::try_from(screen.prompt.len()).unwrap_or(1),
            u16::try_from(screen.request.len()).unwrap_or(0),
            screen.live.is_some(),
            u16::try_from(screen.agents.len()).unwrap_or(0),
            u16::try_from(screen.pending.len()).unwrap_or(0),
        );
        let height = usize::from(
            view.tail
                .height
                .saturating_sub(u16::from(screen.breadcrumb.is_some())),
        );
        let theme = self.theme;
        let tail = fullscreen_tail(
            &mut self.renderer,
            &mut self.state,
            now,
            width,
            height,
            theme,
        );
        let grew = self.tail_rows.0 == width && tail.rows > self.tail_rows.1;
        self.note_output(grew, self.state.scroll.following() && self.focused);
        self.tail_rows = (width, tail.rows);
        self.page_rows = height;
        self.click_top = view.tail.y + u16::from(screen.breadcrumb.is_some());
        self.click_rows = tail.targets;
        self.breadcrumb_row =
            (screen.breadcrumb.is_some() && view.tail.height > 0).then_some(view.tail.y);
        let panel = agents::panel(&self.state);
        self.mouse_view = Some(view);
        self.popup_area = popup_area(area, view.rule.y, screen.popup.len());
        self.agent_hits = agent_hits(
            &panel,
            self.view.agent_index(&panel),
            self.view.agent_scroll,
            view.agents,
            screen.agents.len(),
        );
        screen.tail = tail.lines;
        if self.state.home_visible() {
            screen.tail = self.home_tail(&screen, area);
        }
        if !self.state.scroll.following() {
            screen.rule = Some(layout::latest_rule(
                self.state.scroll.offset(),
                width,
                theme,
            ));
        }
        self.select_map =
            crate::select::selectable(&screen, &prompt, Rect::new(0, 0, width, size.height));
        let hover = if self.view.popup.is_none() && self.state.overlays.is_empty() {
            self.hover.and_then(|position| {
                self.latest_hit()
                    .filter(|area| area.contains(position.into()))
                    .map(Hover::Latest)
                    .or_else(|| {
                        hover_target(
                            position,
                            width,
                            &self.agent_hits,
                            self.breadcrumb_row,
                            self.click_top,
                            &self.click_rows,
                        )
                    })
            })
        } else {
            None
        };
        let map = &self.select_map;
        let selection = self.selection;
        let copy = std::mem::take(&mut self.copy_selection);
        let mut copied = None;
        self.terminal.terminal_mut().draw(|frame| {
            render_screen(frame, &screen, theme);
            if let Some(selection) = selection
                && copy
            {
                copied = Some(selection.text(map, frame.buffer_mut()));
            }
            if let Some(hover) = hover {
                paint_hover(frame.buffer_mut(), hover, theme);
            }
            if let Some(selection) = selection {
                selection.paint(map, frame.buffer_mut());
            }
        })?;
        if let Some(text) = copied.filter(|text| !text.trim().is_empty()) {
            let copied = terminal::copy_to_clipboard(&text)?;
            self.send(Msg::Notice {
                text: terminal::clipboard_notice(copied).to_string(),
                error: false,
            });
        }
        Ok(())
    }

    fn draw_inline(&mut self) -> io::Result<()> {
        self.renderer.set_compact(false);
        let size = self.terminal.terminal_mut().size()?;
        if Rect::new(0, 0, size.width, size.height) != self.last_area {
            self.terminal.anchor_bottom()?;
            self.last_area = Rect::new(0, 0, size.width, size.height);
        }
        let width = size.width;
        self.last_width = width;
        let active = self.state.active_session().map(str::to_string);
        let now = self.state.connection.now();
        if self.history_view {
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
            let hint = Line::from("history · PgUp/PgDn to read · Esc to return")
                .style(self.theme.style(TextRole::Dim));
            self.terminal.terminal_mut().draw(|frame| {
                let area = frame.area();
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

        let page = if self.reemit_all {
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
            let mut rows = Vec::new();
            if let Some(omitted) = page.omitted {
                rows.push(omitted);
                rows.push(Line::default());
            }
            rows.extend(page.rows);
            if !rows.is_empty() {
                self.terminal.insert(&rows)?;
                self.note_output(true, self.focused);
            }
            self.renderer.mark_committed(&page.ids);
            self.renderer.mark_committed(&page.omitted_ids);
            self.emitted = active.clone();
        }

        let plan = self.renderer.plan(
            &self.state.blocks(),
            &transcript::subagents(&self.state.workflow, self.state.active_session()),
            holds_commits(&self.state, self.emitted.as_deref()),
            now,
            width,
        );
        if !plan.commit.is_empty() {
            let rows = transcript::commit_lines(&plan);
            self.terminal.insert(&rows)?;
            self.note_output(true, self.focused);
            self.renderer.mark_committed(&plan.commit_ids());
        }
        if self.focused {
            self.note_output(false, true);
        }

        self.dialog_rows = dialog_body(layout::inline_height(size.height));
        let inline = layout::inline_height(size.height);
        let (mut screen, _) = self.screen(transcript::tail_lines(&plan), width, inline);
        if self.state.home_visible() {
            screen.tail = self.home_tail(&screen, Rect::new(0, 0, width, inline));
        }
        let theme = self.theme;
        self.terminal
            .terminal_mut()
            .draw(|frame| render_screen(frame, &screen, theme))?;
        terminal::record_viewport(self.terminal.viewport_top());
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
    ) -> (Screen, crate::select::Prompt) {
        let now = self.state.connection.now();
        let pending_requests = pending(&self.state);
        let mut interrupt = self.keymap.interrupt.label();
        if interrupt == "esc" && !self.view.trail.is_empty() {
            interrupt = "/interrupt".to_string();
        }
        let live = self
            .state
            .workflow
            .live()
            .map(|line| crate::workflow::line::line(line, now, self.theme))
            .or_else(|| agents::working(&self.state, now, &interrupt, width, self.theme));
        let panel = agents::panel(&self.state);
        let agent_index = self.view.agent_index(&panel);
        let agents = agents::panel_lines(
            &panel,
            agent_index,
            self.view.agent_scroll,
            now,
            width,
            self.theme,
        );
        let scope = self.state.request_scope();
        let requested = self.state.requests.permission_in(&scope).is_some()
            || self.state.requests.form_in(&scope).is_some();
        let rows = dialog_height(width, height, live.is_some(), agents.len());
        let filter = self.dialog_filter();
        let (head_rows, tail_rows) = dialog_chrome(rows, filter.is_some(), true);
        let overlay = self.overlay(width, rows.saturating_sub(head_rows + tail_rows));
        let popup = self
            .view
            .popup
            .as_ref()
            .filter(|_| !requested)
            .map(|popup| composer::popup_lines(popup, width, self.theme))
            .unwrap_or_default();
        let pending = self.state.pending_prompts();
        let pending_rows = u16::try_from(pending.len()).unwrap_or(3).min(3);
        let rows = usize::from(
            layout::viewport_with_pending(
                Rect::new(0, 0, width, height),
                u16::try_from(rows).unwrap_or(u16::MAX),
                0,
                live.is_some(),
                u16::try_from(agents.len()).unwrap_or(0),
                pending_rows,
            )
            .prompt
            .height,
        );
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
                        && !self.state.stem_run()
                        && self.view.agent_focus.is_none(),
                    self.state.prompt_suggestion().filter(|_| {
                        width >= 20
                            && !self.history_view
                            && agent_index.is_none()
                            && self.view.popup.is_none()
                    }),
                ),
            ),
        };
        let kind = if overlay.is_some() {
            if self
                .state
                .overlays
                .top_surface()
                .is_some_and(|surface| surface.kind() == Overlay::Answer)
            {
                crate::select::Prompt::Text
            } else {
                crate::select::Prompt::Chrome
            }
        } else if requested {
            crate::select::Prompt::Chrome
        } else {
            crate::select::Prompt::Draft(composer::copy_rows(
                &self.state,
                width.saturating_sub(layout::COMPOSER_INSET),
                self.theme,
            ))
        };
        let pending_height = layout::viewport_with_pending(
            Rect::new(0, 0, width, height),
            u16::try_from(prompt.len()).unwrap_or(1),
            0,
            live.is_some(),
            u16::try_from(agents.len()).unwrap_or(0),
            pending_rows,
        )
        .pending
        .height;
        let screen = Screen {
            breadcrumb: self.breadcrumb(width),
            tail,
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
            status: self.status_line(pending_requests, width),
        };
        (screen, kind)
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
            wiring::CLIENT_VERSION
                .split_once('+')
                .map_or(wiring::CLIENT_VERSION, |(version, _)| version),
            area.width,
            height,
            self.theme,
        )
    }

    fn latest_hit(&self) -> Option<Rect> {
        let view = self.mouse_view?;
        let hit = latest_hit(Some(view), self.state.scroll.offset(), self.theme)?;
        let room = self
            .retry_line(view.rule.width)
            .map_or(view.rule.width, |line| {
                view.rule
                    .width
                    .saturating_sub(layout::measured(&line) as u16 + 1)
            });
        (hit.right() <= view.rule.x + room).then_some(hit)
    }

    fn retry_line(&self, width: u16) -> Option<Line<'static>> {
        let notice = self.state.retry_notice()?;
        layout::border_notice(notice, width.saturating_sub(4) / 2, self.theme)
    }

    /// The filter typed into the top list dialog; `None` for a dialog that
    /// takes no filter, such as a `/btw` answer.
    fn dialog_filter(&self) -> Option<&str> {
        if self.state.workflow.view().is_some() || self.state.workflow.dialog().is_some() {
            return None;
        }
        let surface = self.state.overlays.top_surface()?;
        (!matches!(surface.kind(), Overlay::Answer | Overlay::Inspect)).then(|| surface.filter())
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
        let text = parts.join(&format!(" {} ", self.theme.arrow()));
        Some(transcript::omitted_line(&text, width, self.theme))
    }

    fn session_label(&self, session_id: &str) -> String {
        self.state
            .sessions
            .get(session_id)
            .and_then(|summary| summary.title.clone())
            .unwrap_or_else(|| session_id.to_string())
    }

    fn status_line(&self, pending_requests: u32, width: u16) -> Line<'static> {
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
            fast: footer.fast,
            waiting: pending_requests,
            questions: u32::try_from(self.state.requests.posted().count()).unwrap_or(u32::MAX),
            subagents: agents::panel(&self.state).running_subs(),
            quiet: self.state.quiet_hidden(),
            connection,
            server_gone: self.state.connection.error() == Some(SERVER_GONE),
            resources: &self.state.resources,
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

/// The rows a dialog in the composer box may take in a view `height` rows
/// tall: all of it but the box's frame, the status and two transcript rows.
pub fn dialog_rows(height: u16) -> usize {
    usize::from(height.saturating_sub(5)).max(4)
}

fn dialog_height(width: u16, height: u16, live: bool, agents: usize) -> usize {
    usize::from(
        layout::viewport_layout(
            Rect::new(0, 0, width, height),
            u16::try_from(dialog_rows(height)).unwrap_or(u16::MAX),
            0,
            live,
            u16::try_from(agents).unwrap_or(u16::MAX),
        )
        .prompt
        .height,
    )
}

/// The blank row and the key hint under a dialog's body.
const DIALOG_FOOTER_ROWS: usize = 2;

/// The body rows before the first draw has measured the terminal.
const OVERLAY_BODY_ROWS: usize = 12;

fn dialog_body(height: u16) -> usize {
    dialog_rows(height).saturating_sub(DIALOG_FOOTER_ROWS)
}

/// How long a stream message waits for its frame, `since_draw` after the last.
pub fn draw_wait(since_draw: Duration) -> Duration {
    DRAW_GAP.saturating_sub(since_draw)
}

/// How long the loop sleeps before the next tick.
pub fn tick_period(redraws: bool) -> Duration {
    if redraws { TICK } else { IDLE_TICK }
}

/// Whether a timer tick must repaint: only a moving clock (a running turn, a
/// live workflow, an open progress view or a pending request) is worth a frame.
/// An idle, connected client renders nothing between inputs.
pub fn tick_redraws(state: &AppState) -> bool {
    let live = state.workflow.live().is_some();
    let running = state
        .active_session()
        .is_some_and(|session_id| state.sessions.is_running(session_id));
    let workflow_open = state.workflow.view().is_some() || state.workflow.dialog().is_some();
    let waiting = state
        .active_session()
        .is_some_and(|session_id| state.requests.pending_for(session_id) > 0);
    let agents = agents::panel(state).running() > 0;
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
        && (live
            || state.home_live()
            || running
            || workflow_open
            || waiting
            || agents
            || session_tree_running
            || submitting
            || state.starting_turn().is_some())
}

/// The rows a fullscreen view shows, and what a click on each toggles.
#[derive(Debug, Clone, Default)]
pub struct FullscreenTail {
    pub lines: Vec<Line<'static>>,
    pub targets: Vec<Option<Fold>>,
    /// The rendered row count, so a caller can tell output growth from a redraw.
    pub rows: usize,
}

/// The fullscreen transcript rows a view of `height` rows shows: the omission
/// line of a truncated session, then every retained item joined by a blank
/// row, scrolled by `state.scroll`. Measuring here also pins a scrolled view
/// while new rows arrive below it.
pub fn fullscreen_tail(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
    theme: Theme,
) -> FullscreenTail {
    let head = transcript_head(state, width, theme);
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.workflow, state.active_session());
    let items = transcript::sequence(&blocks, &subagents);
    let total = head.len() + renderer.measure(&items, now, width);
    if std::mem::take(&mut state.history_prepended) {
        state.scroll.measure_prepend(total, height);
    } else {
        state.scroll.measure(total, height);
    }
    let total = match state.jump.take() {
        Some(jump) => {
            let geometry = (head.len(), now, width, height);
            let (total, notice) = apply_jump(
                renderer,
                (&mut state.scroll, &mut state.reading),
                &items,
                &jump,
                geometry,
            );
            state.notice = Some(notice);
            state.notice_until = None;
            total
        }
        None => total,
    };
    let end = total - state.scroll.offset();
    let start = end.saturating_sub(height);
    let shown = start.min(head.len())..end.min(head.len());
    let mut lines: Vec<Line<'static>> = head
        .get(shown.clone())
        .map(<[Line<'static>]>::to_vec)
        .unwrap_or_default();
    let mut targets = vec![None; shown.len()];
    let rows = start.saturating_sub(head.len())..end.saturating_sub(head.len());
    renderer.append_view(&items, rows, &mut lines, &mut targets);
    FullscreenTail {
        lines,
        targets,
        rows: total,
    }
}

/// Scroll the fullscreen view to a search hit or back to a remembered place,
/// and return the new row count. A hit is revealed and the place it left is
/// remembered; a block that is no longer shown is reported and nothing moves.
fn apply_jump(
    renderer: &mut Renderer,
    (scroll, back): (&mut TranscriptScroll, &mut Back),
    items: &[transcript::Item<'_>],
    jump: &Jump,
    (head, now, width, height): (usize, f64, u16, usize),
) -> (usize, Notice) {
    let total = head + renderer.measure(items, now, width);
    let back_home = "back where the jump started";
    let (id, within, missing) = match jump {
        Jump::Return(reading) if reading.follow => {
            scroll.follow();
            return (total, Notice::info(back_home));
        }
        Jump::Hit(id) => (id, 0, "that match is not in the shown transcript"),
        Jump::Return(reading) => (
            &reading.block,
            reading.row,
            "that reading position is no longer retained",
        ),
    };
    if renderer.span(items, id).is_none() {
        return (total, Notice::error(missing));
    }
    if matches!(jump, Jump::Hit(_)) {
        let top = total
            .saturating_sub(scroll.offset() + height)
            .saturating_sub(head);
        if let Some((block, row)) = renderer.locate(items, top) {
            let follow = scroll.following();
            back.push(Reading { block, row, follow });
        }
        renderer.reveal(items, id);
    }
    let total = head + renderer.measure(items, now, width);
    scroll.measure(total, height);
    if let Some(span) = renderer.span(items, id) {
        scroll.jump_to(head + span.start + within.min(span.len()));
    }
    let said = match jump {
        Jump::Hit(_) => "jumped to the match; /return goes back",
        Jump::Return(_) => back_home,
    };
    (total, Notice::info(said))
}

/// Expand or collapse `fold` in the fullscreen view and keep the rows above
/// it where they were, so the clicked row stays under the pointer.
pub fn toggle_fold(
    renderer: &mut Renderer,
    state: &mut AppState,
    fold: Fold,
    now: f64,
    width: u16,
    height: usize,
    theme: Theme,
) {
    refold(renderer, state, now, width, height, theme, |renderer| {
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
    refold(renderer, state, now, width, height, theme, |renderer| {
        renderer.set_expand_all(!renderer.expand_all());
    });
}

fn refold(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
    theme: Theme,
    apply: impl FnOnce(&mut Renderer),
) {
    let head = transcript_head(state, width, theme).len();
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.workflow, state.active_session());
    let items = transcript::sequence(&blocks, &subagents);
    let before = renderer.measure(&items, now, width);
    apply(renderer);
    let after = renderer.measure(&items, now, width);
    let following = state.scroll.following();
    // A scrolled view already keeps its top row when the transcript grows.
    state.scroll.measure(head + after, height);
    let delta = isize::try_from(after).unwrap_or(isize::MAX)
        - isize::try_from(before).unwrap_or(isize::MAX);
    if (following && delta > 0) || delta < 0 {
        state.scroll.scroll(-delta);
    }
}

/// The omission line above a truncated fullscreen transcript.
fn transcript_head(state: &AppState, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let truncated = state
        .active_session()
        .is_some_and(|session_id| state.transcript.truncated(session_id));
    if !truncated {
        return Vec::new();
    }
    vec![
        transcript::omitted_line(plasma_tui_core::OMITTED_LINE, width, theme),
        Line::default(),
    ]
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
    u32::try_from(
        state.requests.permissions().len() + state.requests.forms().len()
            - state.requests.posted().count(),
    )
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
            let msg = wiring::execute(&client, location.as_ref(), effect).await;
            let _ = tx.send(msg);
        }
    });
    ordered_tx
}

fn spawn_input(tx: UnboundedSender<Input>) {
    std::thread::spawn(move || {
        loop {
            let mut idle = false;
            let ready = {
                // The poll and read must both hold the lock: a cursor-position
                // reply the renderer is waiting for must never be consumed here.
                let _guard = terminal::lock_io();
                match event::poll(Duration::ZERO) {
                    Ok(true) => Some(event::read()),
                    Ok(false) => {
                        idle = true;
                        None
                    }
                    Err(_) => break,
                }
            };
            if idle {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            match ready {
                Some(Ok(event::Event::Key(key))) => {
                    if tx.send(Input::Key(key)).is_err() {
                        break;
                    }
                }
                Some(Ok(event::Event::Paste(text))) => {
                    if tx.send(Input::Paste(text)).is_err() {
                        break;
                    }
                }
                Some(Ok(event::Event::Resize(_, _))) => {
                    if tx.send(Input::Resize).is_err() {
                        break;
                    }
                }
                Some(Ok(event::Event::FocusGained)) => {
                    if tx.send(Input::Focus(true)).is_err() {
                        break;
                    }
                }
                Some(Ok(event::Event::FocusLost)) => {
                    if tx.send(Input::Focus(false)).is_err() {
                        break;
                    }
                }
                Some(Ok(event::Event::Mouse(mouse))) => {
                    let input = match mouse.kind {
                        MouseEventKind::ScrollUp => {
                            Input::Wheel(-WHEEL_ROWS, mouse.column, mouse.row)
                        }
                        MouseEventKind::ScrollDown => {
                            Input::Wheel(WHEEL_ROWS, mouse.column, mouse.row)
                        }
                        MouseEventKind::Down(MouseButton::Left) => {
                            Input::Mouse(Press::Down, mouse.column, mouse.row)
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            Input::Mouse(Press::Drag, mouse.column, mouse.row)
                        }
                        MouseEventKind::Moved => Input::Mouse(Press::Move, mouse.column, mouse.row),
                        MouseEventKind::Up(MouseButton::Left) => {
                            Input::Mouse(Press::Up, mouse.column, mouse.row)
                        }
                        _ => continue,
                    };
                    if tx.send(input).is_err() {
                        break;
                    }
                }
                Some(Err(_)) | None => break,
            }
        }
    });
}

/// Failed subscribes with no registration before the TUI says the server is
/// not running: a restart leaves the file missing for a moment.
const GONE_AFTER: u32 = 3;

fn stream_error(error: &plasma_protocol::Error, failures: u32) -> String {
    match error {
        plasma_protocol::Error::Registration(_) if failures >= GONE_AFTER => SERVER_GONE.to_owned(),
        other => other.to_string(),
    }
}

fn spawn_events(
    mut events: plasma_protocol::sse::EventClient,
    tx: UnboundedSender<Msg>,
    log: Logger,
) {
    tokio::spawn(async move {
        let mut attempt = 0u32;
        loop {
            match events.subscribe().await {
                Ok(()) => {
                    attempt = 0;
                    log.event(&logging::connection_line("subscribe", "Connected", 0, None));
                    if tx
                        .send(Msg::Connection {
                            status: ConnectionStatus::Connected,
                            attempt,
                            error: None,
                        })
                        .is_err()
                    {
                        return;
                    }
                    let mut reported = plasma_protocol::sse::LiveFrameDrops::default();
                    loop {
                        match events.next().await {
                            Ok(event) => {
                                let drops = events.live_frame_drops();
                                if drops.malformed && !reported.malformed {
                                    log.event("event stream loss: reason=malformed_frame");
                                }
                                if drops.oversized && !reported.oversized {
                                    log.event("event stream loss: reason=oversized_frame");
                                }
                                reported = drops;
                                if tx.send(Msg::Event(Box::new(event))).is_err() {
                                    return;
                                }
                            }
                            Err(error) => {
                                let oversized = events.oversized_frames();
                                let malformed = events.malformed_frames();
                                if oversized > 0 || malformed > 0 {
                                    log.event(&format!(
                                        "event stream dropped frames: oversized={oversized} malformed={malformed}"
                                    ));
                                }
                                log.event(&logging::connection_line(
                                    "read",
                                    "Reconnecting",
                                    attempt.saturating_add(1),
                                    Some(&plasma_protocol::sse::cause(&error)),
                                ));
                                let error = error.to_string();
                                let _ = tx.send(Msg::Connection {
                                    status: ConnectionStatus::Reconnecting,
                                    attempt: attempt.saturating_add(1),
                                    error: Some(error),
                                });
                                break;
                            }
                        }
                    }
                }
                Err(error) => {
                    log.event(&logging::connection_line(
                        "subscribe",
                        "Reconnecting",
                        attempt.saturating_add(1),
                        Some(&plasma_protocol::sse::cause(&error)),
                    ));
                    let error = stream_error(&error, attempt);
                    let _ = tx.send(Msg::Connection {
                        status: ConnectionStatus::Reconnecting,
                        attempt: attempt.saturating_add(1),
                        error: Some(error),
                    });
                }
            }
            attempt = attempt.saturating_add(1);
            let delay = Duration::from_millis(250u64.saturating_mul(1u64 << attempt.min(5)));
            tokio::time::sleep(delay).await;
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hover {
    Agent(u16),
    Action(u16),
    Latest(Rect),
}

fn latest_hit(view: Option<layout::Viewport>, below: usize, theme: Theme) -> Option<Rect> {
    layout::latest_area(view?.rule, below, theme)
}

fn hover_target(
    (column, row): (u16, u16),
    width: u16,
    agents: &[(u16, String)],
    breadcrumb: Option<u16>,
    click_top: u16,
    clicks: &[Option<transcript::Fold>],
) -> Option<Hover> {
    if column >= width {
        return None;
    }
    if agents.iter().any(|(y, _)| *y == row) {
        return Some(Hover::Agent(row));
    }
    if breadcrumb == Some(row)
        || row
            .checked_sub(click_top)
            .and_then(|index| clicks.get(usize::from(index)))
            .is_some_and(Option::is_some)
    {
        return Some(Hover::Action(row));
    }
    None
}

fn paint_hover(buffer: &mut ratatui::buffer::Buffer, hover: Hover, theme: Theme) {
    let area = buffer.area;
    match hover {
        Hover::Agent(row) if row >= area.top() && row < area.bottom() && area.width > 0 => {
            let cell = &mut buffer[(area.x, row)];
            if cell.symbol().trim().is_empty() {
                cell.set_symbol(theme.arrow())
                    .set_style(theme.style(TextRole::Dim));
            }
        }
        Hover::Latest(target) => {
            let target = target.intersection(area);
            for column in target.left()..target.right() {
                let cell = &mut buffer[(column, target.y)];
                cell.set_style(cell.style().patch(theme.style(TextRole::Hover)));
            }
        }
        Hover::Action(row) if row >= area.top() && row < area.bottom() => {
            for column in area.left()..area.right() {
                let cell = &mut buffer[(column, row)];
                if !cell.symbol().trim().is_empty() {
                    cell.set_style(cell.style().patch(theme.style(TextRole::Hover)));
                }
            }
        }
        _ => {}
    }
}

fn goal_click(
    state: &AppState,
    mode: ScreenMode,
    view: Option<layout::Viewport>,
    column: u16,
    row: u16,
) -> Option<Msg> {
    let view = view?;
    (mode == ScreenMode::Fullscreen
        && layout::goal_area(view.status, state.footer().goal.as_ref())
            .contains((column, row).into()))
    .then_some(Msg::PushOverlay {
        overlay: plasma_tui_core::Overlay::Goal,
    })
}

fn popup_area(area: Rect, rule_y: u16, rows: usize) -> Option<Rect> {
    if rows == 0 {
        return None;
    }
    let height = u16::try_from(rows)
        .unwrap_or(1)
        .min(area.height.saturating_sub(2).max(1));
    let y = rule_y.saturating_sub(height).max(area.y);
    Some(Rect::new(area.x, y, area.width, height))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WheelTarget {
    Transcript,
    Agents,
    Request,
    Prompt,
    Popup,
}

fn wheel_target(
    view: layout::Viewport,
    popup: Option<Rect>,
    column: u16,
    row: u16,
) -> Option<WheelTarget> {
    let position = (column, row).into();
    if popup.is_some_and(|area| area.contains(position)) {
        return Some(WheelTarget::Popup);
    }
    [
        (view.agents, WheelTarget::Agents),
        (view.request, WheelTarget::Request),
        (view.prompt, WheelTarget::Prompt),
        (view.tail, WheelTarget::Transcript),
    ]
    .into_iter()
    .find_map(|(area, target)| area.contains(position).then_some(target))
}

fn agent_hits(
    panel: &agents::AgentPanel,
    focus: Option<usize>,
    scroll: Option<usize>,
    area: Rect,
    rendered_rows: usize,
) -> Vec<(u16, String)> {
    if rendered_rows == 0 {
        return Vec::new();
    }
    agents::window(panel, focus, scroll)
        .enumerate()
        .filter_map(|(offset, index)| {
            let row = area.y.saturating_add(u16::try_from(offset).ok()?);
            if row >= area.y.saturating_add(area.height) {
                return None;
            }
            panel.agents[index].session_id.clone().map(|id| (row, id))
        })
        .collect()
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
mod dialog_tests {
    use super::*;
    use crate::theme::{ColorTier, GlyphTier};
    use ratatui::backend::TestBackend;
    use ratatui::{Terminal, TerminalOptions, Viewport};

    #[test]
    fn running_inline_pickers_keep_the_filter_and_third_or_last_selection()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::PushOverlay {
                overlay: Overlay::Palette,
            },
        );
        update(&mut state, Msg::CommandsLoaded(Vec::new()));
        update(&mut state, Msg::OverlayFilter { filter: "s".into() });
        let items = surface_rows(&state, state.overlays.top_surface().ok_or("palette")?)
            .items()
            .to_vec();
        assert!(items.len() > 3);
        for selected in [2, items.len() - 1] {
            let surface = state.overlays.top_surface_mut().ok_or("palette")?;
            let delta = selected as isize - surface.selected() as isize;
            surface.move_selection(delta, items.len());
            for color in [
                ColorTier::TrueColor,
                ColorTier::Ansi256,
                ColorTier::Ansi16,
                ColorTier::Mono,
            ] {
                for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                    let theme = Theme::new(color, glyph);
                    for height in [6, 7, layout::inline_height(24), 9, 10, 24] {
                        for live in [false, true] {
                            for agents in [0, 2] {
                                let rows = dialog_height(80, height, live, agents);
                                if height == 8 && live && agents == 0 {
                                    assert_eq!(rows, 2);
                                }
                                let (head, tail) = dialog_chrome(rows, true, true);
                                let view = overlays::view_in(
                                    &state,
                                    0.0,
                                    78,
                                    rows.saturating_sub(head + tail),
                                    theme,
                                )
                                .ok_or("picker")?;
                                let screen = Screen {
                                    tail: vec![Line::from("transcript")],
                                    live: live.then(|| Line::from("thinking")),
                                    agents: vec![Line::from("agent"); agents],
                                    rule: Some(layout::titled_rule(&view.title, 80, theme)),
                                    prompt: dialog_contents(&view, Some("s"), rows, theme),
                                    ..Screen::default()
                                };
                                assert!(screen.prompt.len() <= rows);
                                let mut terminal = Terminal::with_options(
                                    TestBackend::new(80, 24),
                                    TerminalOptions {
                                        viewport: Viewport::Inline(height),
                                    },
                                )?;
                                terminal.draw(|frame| render_screen(frame, &screen, theme))?;
                                let buffer = terminal.backend().buffer();
                                let rendered = (0..24)
                                    .map(|y| {
                                        (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>()
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                let selection =
                                    format!("{} {}", theme.arrow(), items[selected].title);
                                assert!(rendered.contains(&selection), "{height} rows: {rendered}");
                                if head > 0 {
                                    assert!(
                                        rendered.contains(&format!("{} s", theme.arrow())),
                                        "{rendered}"
                                    );
                                }
                                if tail > 0 {
                                    assert!(rendered.contains("esc"), "{rendered}");
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn picker_chrome_fits_even_without_room_for_gaps_or_hints() {
        let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
        let view = OverlayView {
            title: "picker".into(),
            lines: (0..12).map(|i| Line::from(format!("item {i}"))).collect(),
            footer: Some(Line::from("enter select / esc back")),
        };
        for rows in 0..20 {
            for filter in [None, Some("filter")] {
                let lines = dialog_contents(&view, filter, rows, theme);
                assert!(lines.len() <= rows, "{rows}: {lines:?}");
                if rows > 0 {
                    assert!(lines.iter().any(|line| line.to_string() == "item 0"));
                }
                if rows > 1 && filter.is_some() {
                    assert!(lines[0].to_string().contains("filter"));
                }
            }
        }
        let lines = dialog_contents(&view, Some("filter"), 16, theme);
        assert_eq!(lines.len(), 16);
        assert_eq!(lines[1], Line::default());
        assert_eq!(lines[14], Line::default());
        assert!(lines[15].to_string().contains("esc"));
    }
}

#[cfg(test)]
mod mouse_tests {
    use super::*;
    use plasma_protocol::TaskStatus;
    use ratatui::buffer::Buffer;

    #[test]
    fn latest_mouse_target_matches_the_label_and_hover_changes_no_text() {
        for color in [
            crate::theme::ColorTier::TrueColor,
            crate::theme::ColorTier::Ansi256,
            crate::theme::ColorTier::Ansi16,
            crate::theme::ColorTier::Mono,
        ] {
            for glyph in [
                crate::theme::GlyphTier::Blocks,
                crate::theme::GlyphTier::Ascii,
            ] {
                let theme = Theme::new(color, glyph);
                for width in [0, 1, 5, 6, 10, 20, 40, 80] {
                    let area = Rect::new(0, 0, width, 8);
                    let view = layout::viewport_layout(area, 1, 0, false, 0);
                    let hit = latest_hit(Some(view), 37, theme);
                    assert!(latest_hit(Some(view), 0, theme).is_none());
                    assert!(latest_hit(None, 37, theme).is_none());
                    if let Some(hit) = hit {
                        assert!(!hit.contains((hit.x - 1, hit.y).into()));
                        assert!(!hit.contains((hit.right(), hit.y).into()));
                        let mut buffer = Buffer::empty(area);
                        buffer.set_line(
                            0,
                            view.rule.y,
                            &layout::latest_rule(37, width, theme),
                            width,
                        );
                        let before = buffer.clone();
                        paint_hover(&mut buffer, Hover::Latest(hit), theme);
                        for row in area.top()..area.bottom() {
                            for column in area.left()..area.right() {
                                assert_eq!(
                                    buffer[(column, row)].symbol(),
                                    before[(column, row)].symbol()
                                );
                                if !hit.contains((column, row).into()) {
                                    assert_eq!(buffer[(column, row)], before[(column, row)]);
                                }
                            }
                        }
                    }
                }
            }
        }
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
    fn goal_right_edge_opens_details_but_inline_never_captures_clicks()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        plasma_tui_core::update(
            &mut state,
            Msg::SelectSession {
                session_id: "main".into(),
            },
        );
        state.sessions.set_metadata("main", serde_json::json!({
            "goal": { "text": "ship the release", "status": "paused", "reason": "budget reached" }
        }));
        let view = layout::viewport_layout(Rect::new(0, 0, 80, 24), 1, 0, false, 0);
        let message = goal_click(&state, ScreenMode::Fullscreen, Some(view), 79, 23);
        assert!(matches!(
            message,
            Some(Msg::PushOverlay {
                overlay: plasma_tui_core::Overlay::Goal
            })
        ));
        assert!(goal_click(&state, ScreenMode::Fullscreen, Some(view), 68, 23).is_none());
        assert!(goal_click(&state, ScreenMode::Inline, Some(view), 79, 23).is_none());
        assert!(goal_click(&state, ScreenMode::Fullscreen, None, 79, 23).is_none());
        plasma_tui_core::update(&mut state, message.ok_or("goal click")?);
        let surface = state.overlays.top_surface().ok_or("goal details")?;
        let rows = plasma_tui_core::surface_rows(&state, surface);
        assert!(rows.items()[0].title.contains("ship the release"));
        assert!(rows.items()[0].title.contains("budget reached"));
        Ok(())
    }

    #[test]
    fn hover_uses_actionable_rows() {
        let agents = vec![(2, "child".to_owned())];
        let clicks = vec![None, Some(transcript::Fold::Call("tool".to_owned()))];
        let target = |position| hover_target(position, 80, &agents, Some(4), 6, &clicks);
        assert_eq!(target((0, 2)), Some(Hover::Agent(2)));
        assert_eq!(target((79, 4)), Some(Hover::Action(4)));
        assert_eq!(target((10, 7)), Some(Hover::Action(7)));
        assert_eq!(target((10, 6)), None);
        assert_eq!(target((80, 2)), None);
    }

    #[test]
    fn hover_paints_with_theme_across_tiers() {
        use crate::theme::{ColorTier, GlyphTier};
        use ratatui::style::Modifier;

        for color in [
            ColorTier::TrueColor,
            ColorTier::Ansi256,
            ColorTier::Ansi16,
            ColorTier::Mono,
        ] {
            for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                let theme = Theme::new(color, glyph);
                let mut buffer = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 8, 2));
                buffer[(1, 1)]
                    .set_symbol("x")
                    .set_style(theme.style(TextRole::Error));
                let original = buffer[(1, 1)].style();
                paint_hover(&mut buffer, Hover::Agent(0), theme);
                paint_hover(&mut buffer, Hover::Action(1), theme);
                assert_eq!(buffer[(0, 0)].symbol(), theme.arrow());
                buffer[(0, 0)].set_style(theme.style(TextRole::FormSelected));
                let focused = buffer[(0, 0)].clone();
                paint_hover(&mut buffer, Hover::Agent(0), theme);
                assert_eq!(buffer[(0, 0)], focused);
                assert_eq!(
                    buffer[(1, 1)].fg,
                    original.fg.unwrap_or(ratatui::style::Color::Reset)
                );
                assert!(buffer[(1, 1)].modifier.contains(Modifier::BOLD));
                assert!(!buffer[(1, 1)].modifier.contains(Modifier::UNDERLINED));
                assert!(!buffer[(0, 1)].modifier.contains(Modifier::BOLD));
            }
        }
    }

    #[test]
    fn wheel_targets_the_panel_under_the_pointer() {
        let area = Rect::new(2, 3, 80, 40);
        let view = layout::viewport_layout(area, 4, 3, true, 10);
        for (rect, target) in [
            (view.tail, WheelTarget::Transcript),
            (view.request, WheelTarget::Request),
            (view.prompt, WheelTarget::Prompt),
            (view.agents, WheelTarget::Agents),
        ] {
            assert!(rect.height > 0);
            assert_eq!(wheel_target(view, None, rect.x, rect.y), Some(target));
            assert_eq!(
                wheel_target(view, None, rect.right() - 1, rect.bottom() - 1),
                Some(target)
            );
        }
        assert_eq!(wheel_target(view, None, area.x, view.rule.y), None);
        assert_eq!(wheel_target(view, None, area.x, view.status.y), None);
        assert_eq!(wheel_target(view, None, area.right(), view.tail.y), None);
        assert_eq!(wheel_target(view, None, area.x, area.bottom()), None);

        let popup = popup_area(area, view.rule.y, 3);
        let row = view.rule.y - 1;
        assert_eq!(
            wheel_target(view, popup, area.x, row),
            Some(WheelTarget::Popup)
        );
        assert_eq!(
            wheel_target(view, popup, view.agents.x, view.agents.y),
            Some(WheelTarget::Agents)
        );
        assert_eq!(popup_area(area, view.rule.y, 0), None);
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
            .workflow
            .apply_task(&agent_task("scout", TaskStatus::Running, 1.0)?);
        let mut view = View::default();
        view.focus_agent(&agents::panel(&state), Some(0));
        assert!(
            view.key_context(&state, WorkflowInput::None).agents,
            "empty draft keeps the agent hotkeys"
        );
        state.composer.editor_mut().insert_char('p');
        let context = view.key_context(&state, WorkflowInput::None);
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
                .workflow
                .apply_task(&agent_task(id, TaskStatus::Running, idx as f64)?);
        }
        let mut view = View::default();
        view.focus_agent(&agents::panel(&state), Some(2));

        state
            .workflow
            .apply_task(&agent_task("left", TaskStatus::Completed, 4.0)?);
        let panel = agents::panel(&state);
        assert_eq!(view.agent_index(&panel), Some(1));
        assert_eq!(view.focused_agent_session(&panel), Some("target"));

        state
            .workflow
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
            .workflow
            .apply_task(&agent_task("target", TaskStatus::Running, 1.0)?);
        state
            .workflow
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
        state.workflow.apply_task(&other);
        state
            .workflow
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
            .workflow
            .apply_task(&agent_task("other", TaskStatus::Running, 1.0)?);
        state
            .workflow
            .apply_task(&agent_task("target", TaskStatus::Running, 2.0)?);
        let mut task_only = agent_task("task-only", TaskStatus::Running, 3.0)?;
        task_only.session_id = None;
        state.workflow.apply_task(&task_only);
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
        view.focus_agent(&panel, Some(1));
        assert_eq!(
            view.agent_open_target(&state, &enter),
            Some(Some("other".into()))
        );

        view.focus_agent(&panel, Some(3));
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
        state.workflow.apply_task(&waiting);

        for (idx, task) in [
            (3, task_only),
            (2, agent_task("target", TaskStatus::Running, 2.0)?),
        ] {
            view.focus_agent(&agents::panel(&state), Some(idx));
            assert_eq!(view.agent_index(&agents::panel(&state)), Some(idx));
            let mut completed = task;
            completed.status = TaskStatus::Completed;
            completed.time.updated = 4.0;
            state.workflow.apply_task(&completed);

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
                &view.key_context(state, WorkflowInput::None),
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
    fn agent_hit_rows_follow_window_and_clipping() {
        let panel = agents::AgentPanel {
            agents: (0..10)
                .map(|i| agents::AgentRow {
                    name: String::new(),
                    resumed: false,
                    title: String::new(),
                    status: TaskStatus::Running,
                    started: None,
                    completed: None,
                    input: None,
                    output: None,
                    activity: None,
                    session_id: (i != 3).then(|| i.to_string()),
                    task_id: None,
                    branch: String::new(),
                    current: false,
                })
                .collect(),
        };
        assert_eq!(
            agent_hits(&panel, None, None, Rect::new(0, 10, 80, 4), 10),
            vec![(10, "2".into()), (12, "4".into()), (13, "5".into())]
        );
        assert_eq!(
            agent_hits(&panel, None, Some(0), Rect::new(0, 10, 80, 4), 10),
            vec![(10, "0".into()), (11, "1".into()), (12, "2".into())]
        );
        assert!(agent_hits(&panel, None, None, Rect::new(0, 10, 80, 0), 0).is_empty());
        assert_eq!(
            agent_hits(&panel, Some(0), None, Rect::new(0, 10, 80, 2), 10),
            vec![(10, "0".into()), (11, "1".into())]
        );
    }
}

#[cfg(test)]
mod stream_error_tests {
    use super::*;

    #[test]
    fn a_missing_registration_is_the_server_not_running_after_a_few_failures() {
        let missing = plasma_protocol::Error::Registration("server.toml: not found".into());
        assert!(stream_error(&missing, GONE_AFTER - 1).starts_with("registration: "));
        assert_eq!(stream_error(&missing, GONE_AFTER), SERVER_GONE);
        let refused = plasma_protocol::Error::Retryable("event stream request failed".into());
        assert_eq!(stream_error(&refused, 50), refused.to_string());
    }
}
