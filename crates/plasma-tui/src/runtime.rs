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
use crate::terminal::{self, TerminalSession};
use crate::theme::{ColorTier, TextRole, Theme};
use crate::transcript::{self, Fold, Renderer};
use crate::wiring::{self, LaunchArgs};
use plasma_protocol::{Client, EventClient, LocationQuery};
use plasma_tui_core::{
    AppState, BlockId, BlockKind, Effect, Msg, Overlay, ScreenMode, prepare_paste, surface_rows,
    update,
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
/// The frame cadence (~15 FPS) for the morphing plasma orb on the welcome intro.
const WELCOME_TICK: Duration = Duration::from_millis(66);
/// How long the composer cursor stays shown, then hidden, while idle.
const BLINK: Duration = Duration::from_millis(530);
/// Rows one wheel notch scrolls the transcript.
const WHEEL_ROWS: isize = 3;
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
    !matches!(input, Input::Mouse(Press::Move, _, _) | Input::Resize)
}

/// True for explicit operator interaction (key, paste, click/drag, wheel) that
/// proves the terminal window is active even if a prior `FocusIn` event was
/// dropped by tmux, SSH, or a mobile terminal.
fn is_user_action(input: &Input) -> bool {
    matches!(
        input,
        Input::Key(_)
            | Input::Paste(_)
            | Input::Mouse(Press::Down | Press::Drag | Press::Up, _, _)
            | Input::Wheel(_, _, _)
    )
}

/// What a click or hover on an anchored panel row targets.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AgentHit {
    Session(String),
    Shell(String),
}

/// Everything one draw pass renders. It is built before the terminal is
/// borrowed, which keeps the borrow of the frame short.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    pub breadcrumb: Option<Line<'static>>,
    pub tail: Vec<Line<'static>>,
    /// Anchor `tail` at the top row (for welcome orb / `/home`) instead of the bottom.
    pub tail_from_top: bool,
    pub todos: Vec<Line<'static>>,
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
pub fn key_context(state: &AppState, popup: bool) -> KeyContext {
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
        sideways: state.overlays.top() == Some(Overlay::Settings),
        permission: permission && !overlay,
        form: form && !overlay,
        guard: false,
        running: active.is_some_and(|session_id| state.sessions.is_running(session_id)),
        agents: false,
        child: false,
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
        let avail = view.tail.height - breadcrumb_height;
        let todo_rows = if screen.todos.is_empty() || avail <= 2 {
            0
        } else {
            u16::try_from(screen.todos.len())
                .unwrap_or(u16::MAX)
                .min(avail.saturating_sub(1))
        };
        let todo_gap = u16::from(todo_rows > 0 && avail > todo_rows + 1);
        let tail_h = avail - todo_rows - todo_gap;
        if tail_h > 0 {
            let tail = Rect::new(
                view.tail.x,
                view.tail.y + breadcrumb_height,
                view.tail.width,
                tail_h,
            );
            let rows = if screen.tail_from_top {
                head_rows(&screen.tail, tail.height)
            } else {
                tail_rows(&screen.tail, tail.height)
            };
            frame.render_widget(Paragraph::new(rows), tail);
        }
        if todo_rows > 0 {
            let todos = Rect::new(
                view.tail.x,
                view.tail.y + breadcrumb_height + tail_h + todo_gap,
                view.tail.width,
                todo_rows,
            );
            frame.render_widget(Paragraph::new(head_rows(&screen.todos, todo_rows)), todos);
        }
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
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let mut output = HistoryEmission::default();
    for item in transcript::sequence(&blocks, &subagents)
        .into_iter()
        .take_while(|item| item.complete())
    {
        output.ids.push(item.id().clone());
        output.rows.extend(renderer.render_item(item, now, width));
        output.rows.push(Line::default());
    }
    Some(output)
}

/// Render the recent page for one session: the last 50 messages plus the last
/// turn, an omission line when older history exists, and one blank row between
/// blocks. `None` when there is no session.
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
    let subagents = transcript::subagents(&state.tasks, state.active_session());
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
    Some(output)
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
    fn key_context(&self, state: &AppState) -> KeyContext {
        let mut context = key_context(state, self.popup.is_some());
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
pub(crate) struct Runtime {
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
    stats_polled: Option<Instant>,
    stats_sampler: Arc<tokio::sync::Mutex<crate::system_stats::Sampler>>,
    keymap: KeyMap,
    keys: KeyState,
    guard: RequestGuard,
    guard_held: bool,
    hover: Option<(u16, u16)>,
    /// The fullscreen mouse selection, and whether the next frame copies it.
    selection: Option<crate::select::Selection>,
    copy_selection: bool,
    /// The copyable cells of the last fullscreen frame, computed lazily when a
    /// selection starts or is active, and the snapshot to build it from.
    select_map: crate::select::Map,
    select_snapshot: Option<(Screen, crate::select::Prompt, Rect)>,
    chrome_press: Option<(u16, u16)>,
    view: View,
    mode: ScreenMode,
    /// Transcript rows the last fullscreen frame showed, for paging.
    page_rows: usize,
    /// What a click on each transcript row of the last fullscreen frame
    /// toggles, from the screen row `click_top` down.
    click_rows: Vec<Option<Fold>>,
    click_top: u16,
    agent_hits: Vec<(u16, AgentHit)>,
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
    /// Whether the top orb banner has been committed into inline scrollback
    /// since launch or the last screen/session reset.
    banner_committed: bool,
    /// Whether the live morphing Plasma orb header was on screen in the last frame.
    banner_visible: bool,
    /// Rewrite every retained block on the next draw (`ctrl+l`).
    reemit_all: bool,
    history_view: bool,
    history_body: Option<Rect>,
    /// Active live output stream viewer for an anchored background shell command.
    shell_view: Option<crate::shell_view::ShellView>,
    shell_body: Option<Rect>,
    shell_latest: Option<Rect>,
    /// The width of the last draw, used for request-zone scrolling.
    last_width: u16,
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
        spawn_input(input_tx);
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
        let mut renderer = Renderer::new(theme);
        renderer.set_clickable(mode == ScreenMode::Fullscreen);
        Ok(Self {
            state,
            renderer,
            terminal,
            theme,
            client,
            location: args.directory.map(LocationQuery::directory),
            inbox,
            inputs,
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
            hover: None,
            selection: None,
            copy_selection: false,
            select_map: crate::select::Map::default(),
            select_snapshot: None,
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
            banner_committed: false,
            banner_visible: true,
            reemit_all: false,
            history_view: false,
            history_body: None,
            shell_view: None,
            shell_body: None,
            shell_latest: None,
            last_width: 80,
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
        let mut next_tick = tokio::time::Instant::now() + TICK;
        let mut next_welcome = tokio::time::Instant::now() + WELCOME_TICK;
        let mut was_animating = false;
        self.spawn_effects();
        let result = loop {
            // A stream message only marks the screen dirty; the next input or
            // tick draws it, so a burst of deltas costs one frame.
            let animate_welcome = self.focused
                && self.banner_visible
                && !self.state.home_visible()
                && !self.history_view
                && self.shell_view.is_none();
            if animate_welcome && !was_animating {
                next_welcome = tokio::time::Instant::now() + WELCOME_TICK;
            }
            was_animating = animate_welcome;
            let (frame, ticked) = tokio::select! {
                biased;
                Some(input) = self.inputs.recv() => {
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
                    let effects = self.reduce(Msg::Tick { now: now_ms() });
                    self.effects.extend(effects);
                    self.dirty = true;
                    next_welcome = tokio::time::Instant::now() + WELCOME_TICK;
                    (true, None)
                }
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
        self.terminal.restore();
        if result.is_ok()
            && !terminal::stop_requested()
            && let Some(session_id) = self.resumable_session()
        {
            let color = std::io::stdout().is_terminal()
                && self.theme.color_tier() != ColorTier::Mono
                && std::env::var("TERM").is_ok_and(|t| t != "dumb");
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
        if !matches!(input, Input::Mouse(..) | Input::Focus(_)) && self.selection.take().is_some() {
            self.dirty = true;
        }
        match input {
            Input::Mouse(press, column, row) => {
                match press {
                    Press::Move => {
                        let position = (column, row);
                        if self.hover == Some(position) {
                            return;
                        }
                        let enabled = self.view.popup.is_none() && self.state.overlays.is_empty();
                        let latest = enabled.then(|| self.latest_hit()).flatten();
                        let map = HoverMap {
                            enabled,
                            latest,
                            width: self.last_width,
                            agents: &self.agent_hits,
                            breadcrumb: self.breadcrumb_row,
                            click_top: self.click_top,
                            clicks: &self.click_rows,
                        };
                        if move_hover(&mut self.hover, position, &map) {
                            self.dirty = true;
                        }
                        return;
                    }
                    Press::Down => {
                        self.hover = None;
                        self.chrome_press = None;
                        if let Some((screen, prompt, area)) = self.select_snapshot.take() {
                            self.select_map = crate::select::selectable(&screen, &prompt, area);
                        }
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
        if context.overlay {
            for value in text.chars().filter(|value| *value != '\n') {
                self.filter_push(value);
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
                Action::Quit => self.quit = true,
                Action::Back => {
                    self.shell_view = None;
                    self.shell_body = None;
                    self.shell_latest = None;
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
                _ => {}
            }
            return;
        }
        if self.history_view {
            match action {
                Action::Back | Action::Quit => {
                    self.history_view = false;
                    self.history_body = None;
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
        match action {
            Action::Quit => self.quit = true,
            Action::Interrupt => self.send(Msg::Interrupt),
            Action::ClearDraft => {
                if !self.state.composer.draft().is_empty()
                    || self.state.composer.mode() == plasma_tui_core::Mode::Shell
                {
                    self.state.composer.clear_draft();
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
                    .agent_index(&panel)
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
                if action == Action::OpenChild && self.view.agent_focus.is_some() {
                    let panel = agents::panel(&self.state);
                    if let Some(row) = self
                        .view
                        .agent_index(&panel)
                        .and_then(|idx| panel.agents.get(idx))
                        && row.kind == agents::RowKind::Shell
                        && let Some(task_id) = row.task_id.clone()
                    {
                        self.open_shell_view(task_id);
                        return;
                    }
                }
                // The runtime owns these drill-downs so Escape returns to the parent.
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
                // Escape returns to the session left behind when a list opens a new one.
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
            if value == 'r' && self.state.overlays.top() == Some(Overlay::Sessions) {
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
        if self.context().agents {
            self.move_agent(delta);
            return;
        }
        // Down from an empty draft moves focus into the agents.
        let panel = agents::panel(&self.state);
        let focus = if delta > 0 && panel.agents.len() > 1 && self.state.composer.draft().is_empty()
        {
            Some(agents::window(&panel, None, self.view.agent_scroll).start)
        } else if delta < 0 {
            return self.edit_with_history(|editor| editor.move_up_or_history());
        } else {
            return self.edit_with_history(|editor| editor.move_down_or_history());
        };
        self.view.focus_agent(&panel, focus);
        self.dirty = true;
    }

    fn wheel(&mut self, delta: isize, column: u16, row: u16) {
        if let Some(view) = self.shell_view.as_mut() {
            if self
                .shell_body
                .is_some_and(|body| body.contains((column, row).into()))
            {
                view.scroll.scroll(delta);
                self.dirty = true;
            }
            return;
        }
        if self.mode == ScreenMode::Inline {
            if self.history_view
                && self
                    .history_body
                    .is_some_and(|body| body.contains((column, row).into()))
            {
                self.scroll_transcript(delta);
            }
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
            Some(WheelTarget::Prompt) => self.scroll(delta.signum()),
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
    /// fullscreen view captures the mouse (plus the inline shell/history views);
    /// a completion popup covers the transcript rows under it.
    fn click(&mut self, column: u16, row: u16) {
        if column >= self.last_width {
            return;
        }
        if let Some(view) = self.shell_view.as_mut() {
            if self.breadcrumb_row == Some(row) {
                self.shell_view = None;
                self.shell_body = None;
                self.shell_latest = None;
                self.dirty = true;
                return;
            }
            if self
                .shell_latest
                .is_some_and(|area| area.contains((column, row).into()))
            {
                view.scroll.follow();
                self.dirty = true;
                return;
            }
            return;
        }
        if self.mode != ScreenMode::Fullscreen
            || self.view.popup.is_some()
            || !self.state.overlays.is_empty()
        {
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
        if let Some((_, target)) = self.agent_hits.iter().find(|(y, _)| *y == row) {
            match target.clone() {
                AgentHit::Session(session) => self.open_session(session),
                AgentHit::Shell(task_id) => self.open_shell_view(task_id),
            }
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

    fn open_shell_view(&mut self, task_id: String) {
        let mut view = crate::shell_view::ShellView::new(task_id);
        let log = self
            .state
            .tasks
            .task(&view.task_id)
            .and_then(|task| task.log.as_deref());
        let _ = view.refresh(log);
        self.shell_view = Some(view);
        self.shell_body = None;
        self.shell_latest = None;
        self.history_view = false;
        self.history_body = None;
        self.view.popup = None;
        self.view.popup_dismissed = true;
        self.hover = None;
        self.selection = None;
        self.select_snapshot = None;
        self.select_map = crate::select::Map::default();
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
        let had_invalid_payload = self.state.connection.invalid_known_payload();
        let effects = update_preserving_agent_selection(&mut self.state, msg);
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
        if active_after != active_before {
            self.view.agent_focus = None;
            self.view.agent_scroll = None;
            if active_after.is_none() {
                self.view.trail = Trail::default();
            }
            terminal::record_tmux_session(active_after.as_deref());
            self.history_view = false;
            self.history_body = None;
            self.shell_view = None;
            self.shell_body = None;
            self.shell_latest = None;
            self.banner_committed = false;
            self.banner_visible = true;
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
            if view.refresh(log) {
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
        // The input thread must not consume replies to the keyboard probe.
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
                    self.history_view = false;
                    self.history_body = None;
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
        self.select_snapshot = None;
        self.select_map = crate::select::Map::default();
        self.emitted = None;
        self.banner_committed = false;
        self.banner_visible = true;
        self.shell_body = None;
        self.shell_latest = None;
        self.state.scroll.follow();
        self.state.screen = self.mode;
        self.dirty = true;
    }

    /// Clear the terminal and its scrollback for `/clear`.
    fn clear_screen(&mut self) {
        let _ = self.terminal.clear_scrollback();
        self.renderer.reset();
        self.select_snapshot = None;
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
        let capture_mouse = self.history_view || self.shell_view.is_some();
        if !capture_mouse {
            self.terminal.set_history_mouse(false)?;
        }
        let drawn = self
            .terminal
            .begin_frame(size)
            .and_then(|()| match self.mode {
                ScreenMode::Fullscreen => self.draw_fullscreen(size),
                ScreenMode::Inline => self.draw_inline(size),
            });
        self.terminal.end_frame()?;
        drawn?;
        if capture_mouse {
            self.terminal.set_history_mouse(true)?;
        }
        Ok(())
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
            let _ = view.refresh(task.as_ref().and_then(|t| t.log.as_deref()));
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
                        format!("stop {}? y/n", ask.label),
                        theme.style(TextRole::Waiting),
                    ),
                ]),
                width,
                theme,
            )
        } else {
            crate::shell_view::footer_line(running, following, width, theme)
        };

        self.banner_visible = false;
        self.click_rows.clear();
        self.agent_hits.clear();
        self.mouse_view = None;
        self.popup_area = None;
        self.select_snapshot = None;
        self.select_map = crate::select::Map::default();
        self.selection = None;
        self.page_rows = usize::from(body_h.max(1));

        let mut shell_body = None;
        let mut breadcrumb_row = None;
        let mut shell_latest = None;
        let hover_pos = (self.mode == ScreenMode::Fullscreen)
            .then_some(self.hover)
            .flatten();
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
            breadcrumb_row = Some(area.y);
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
                shell_body = Some(body);
                frame.render_widget(Paragraph::new(body_lines), body);
            }
            if show_latest {
                let rule_rect = Rect::new(area.x, area.bottom() - 2, area.width, 1);
                shell_latest = layout::latest_area(rule_rect, scroll_offset, theme);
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
            if let Some(pos) = hover_pos {
                let hover = HoverMap {
                    enabled: true,
                    latest: shell_latest,
                    width: area.width,
                    agents: &[],
                    breadcrumb: breadcrumb_row,
                    click_top: 0,
                    clicks: &[],
                }
                .resolve(pos);
                if let Some(hover) = hover {
                    paint_hover(frame.buffer_mut(), hover, theme);
                }
            }
        })?;
        self.shell_body = shell_body;
        self.breadcrumb_row = breadcrumb_row;
        self.shell_latest = shell_latest;
        Ok(())
    }

    fn draw_fullscreen(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        let width = size.width;
        self.last_width = width;
        if self.shell_view.is_some() {
            return self.draw_shell_view(size);
        }
        self.shell_body = None;
        self.shell_latest = None;
        let now = self.state.connection.now();
        let panel = agents::panel(&self.state);
        let (mut screen, prompt) = self.screen(Vec::new(), width, size.height, &panel);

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
        let todo_take = if screen.todos.is_empty() || avail_tail <= 2 {
            0
        } else {
            let r = u16::try_from(screen.todos.len())
                .unwrap_or(u16::MAX)
                .min(avail_tail.saturating_sub(1));
            r + u16::from(avail_tail > r + 1)
        };
        let height = usize::from(avail_tail.saturating_sub(todo_take));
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
        self.click_top = view.tail.y + u16::from(screen.breadcrumb.is_some());
        self.click_rows = tail.targets;
        self.breadcrumb_row =
            (screen.breadcrumb.is_some() && view.tail.height > 0).then_some(view.tail.y);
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
        let selection = self.selection;
        let copy = std::mem::take(&mut self.copy_selection);
        if selection.is_some() {
            self.select_map = crate::select::selectable(&screen, &prompt, area);
            self.select_snapshot = None;
        }
        let hover = self.current_hover();
        let map = &self.select_map;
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
        if selection.is_none() {
            self.select_snapshot = Some((screen, prompt, area));
        }
        if let Some(text) = copied.filter(|text| !text.trim().is_empty()) {
            let copied = terminal::copy_to_clipboard(&text)?;
            self.send(Msg::Notice {
                text: terminal::clipboard_notice(copied).to_string(),
                error: false,
            });
        }
        Ok(())
    }

    fn draw_inline(&mut self, size: ratatui::layout::Size) -> io::Result<()> {
        let width = size.width;
        self.last_width = width;
        let active = self.state.active_session().map(str::to_string);
        let now = self.state.connection.now();
        if self.shell_view.is_some() {
            self.terminal.clear_top()?;
            return self.draw_shell_view(size);
        }
        self.shell_body = None;
        self.shell_latest = None;
        if self.history_view {
            self.terminal.clear_top()?;
            self.banner_visible = false;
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
            let mut history_body = None;
            self.terminal.terminal_mut().draw(|frame| {
                let area = frame.area();
                let body = Rect {
                    height: area.height.saturating_sub(1),
                    ..area
                };
                history_body = Some(body);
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
            self.history_body = history_body;
            return Ok(());
        }

        // A DEC scrolling region needs two rows above the viewport.
        // Keep blocks in the live tail until there is room to commit them.
        let inline = layout::inline_height(size.height);
        let above = size.height.saturating_sub(inline);
        let can_commit = above >= 2;
        let panel = agents::panel(&self.state);
        let (preview, _) = self.screen(Vec::new(), width, inline, &panel);
        let preview_view = layout::viewport_with_pending(
            Rect::new(0, 0, width, inline),
            u16::try_from(preview.prompt.len()).unwrap_or(1),
            u16::try_from(preview.request.len()).unwrap_or(0),
            preview.live.is_some(),
            u16::try_from(preview.agents.len()).unwrap_or(0),
            u16::try_from(preview.pending.len()).unwrap_or(0),
        );
        let tail_budget = usize::from(
            preview_view
                .tail
                .height
                .saturating_sub(u16::from(preview.breadcrumb.is_some())),
        );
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
            let mut rest = Vec::new();
            if let Some(omitted) = page.omitted {
                rest.push(omitted);
                rest.push(Line::default());
            }
            rest.extend(page.rows);
            if !rest.is_empty() {
                if !self.banner_committed && !self.state.home_visible() {
                    let banner = self.welcome_banner(width, above.max(1));
                    let mut after = Vec::with_capacity(rest.len() + 1);
                    if !banner.is_empty() {
                        after.push(Line::default());
                    }
                    after.extend(rest);
                    self.terminal.insert_with_banner(&banner, &after, size)?;
                    self.banner_committed = !banner.is_empty();
                } else {
                    self.terminal.clear_top()?;
                    self.terminal.insert(&rest)?;
                }
                self.note_output(true, self.focused);
            }
            self.renderer.mark_committed(&page.ids);
            self.renderer.mark_committed(&page.omitted_ids);
            self.emitted = active.clone();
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
                    self.terminal.insert_with_banner(&banner, &after, size)?;
                    self.banner_committed = !banner.is_empty();
                } else {
                    self.terminal.clear_top()?;
                    self.terminal.insert(&committed)?;
                }
                self.note_output(true, self.focused);
            }
            self.renderer.mark_committed(&plan.commit_ids());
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
                self.terminal.paint_top(&welcome, size)?;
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
            self.banner_visible = self.terminal.repaint_committed_banner(&banner, size)?;
        }
        let (mut screen, _) = self.screen(tail_lines, width, inline, &panel);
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
    ) -> (Screen, crate::select::Prompt) {
        let now = self.state.connection.now();
        let pending_requests = pending(&self.state);
        let interrupt = self.keymap.interrupt.label();
        let live = agents::working(&self.state, now, &interrupt, width, self.theme);
        let agent_index = self.view.agent_index(panel);
        let agents = agents::panel_lines(
            panel,
            agent_index,
            self.view.agent_scroll,
            now,
            width,
            self.theme,
        );
        let scope = self.state.request_scope();
        let requested = self.state.requests.permission_in(&scope).is_some()
            || self.state.requests.form_in(&scope).is_some();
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
                        && self.view.agent_focus.is_none(),
                ),
            ),
        };
        let kind = if overlay.is_some() || requested {
            crate::select::Prompt::Chrome
        } else {
            crate::select::Prompt::Draft(composer::copy_rows(
                &self.state,
                width.saturating_sub(layout::COMPOSER_INSET),
                self.theme,
            ))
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
        let screen = Screen {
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
            wiring::VERSION
                .split_once('+')
                .map_or(wiring::VERSION, |(version, _)| version),
            area.width,
            height,
            self.theme,
        )
    }

    fn current_hover(&self) -> Option<Hover> {
        let position = self.hover?;
        let enabled = self.view.popup.is_none() && self.state.overlays.is_empty();
        HoverMap {
            enabled,
            latest: enabled.then(|| self.latest_hit()).flatten(),
            width: self.last_width,
            agents: &self.agent_hits,
            breadcrumb: self.breadcrumb_row,
            click_top: self.click_top,
            clicks: &self.click_rows,
        }
        .resolve(position)
    }

    fn latest_hit(&self) -> Option<Rect> {
        if self.shell_view.is_some() {
            return self.shell_latest;
        }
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

    /// The filter typed into the top list dialog.
    fn dialog_filter(&self) -> Option<&str> {
        Some(self.state.overlays.top_surface()?.filter())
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

/// The rows a dialog in the composer box may take in a view `height` rows
/// tall: all of it but the box's frame, the status and two transcript rows.
pub fn dialog_rows(height: u16) -> usize {
    usize::from(height.saturating_sub(5)).max(4)
}

fn dialog_height(width: u16, height: u16, live: bool, agents: usize, pending_rows: u16) -> usize {
    usize::from(
        layout::viewport_with_pending(
            Rect::new(0, 0, width, height),
            u16::try_from(dialog_rows(height)).unwrap_or(u16::MAX),
            0,
            live,
            u16::try_from(agents).unwrap_or(u16::MAX),
            pending_rows,
        )
        .prompt
        .height,
    )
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
    fullscreen_tail_with_banner(renderer, state, now, width, height, theme, Vec::new()).0
}

fn fullscreen_tail_with_banner(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
    theme: Theme,
    banner: Vec<Line<'static>>,
) -> (FullscreenTail, bool) {
    let banner_rows = banner.len();
    let mut head = banner;
    let transcript_head = transcript_head(state, width, theme);
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let items = transcript::sequence(&blocks, &subagents);
    let body_rows = renderer.measure(&items, now, width);
    if !head.is_empty() && (!transcript_head.is_empty() || body_rows > 0) {
        head.push(Line::default());
    }
    head.extend(transcript_head);
    let total = head.len() + body_rows;
    if std::mem::take(&mut state.history_prepended) {
        state.scroll.measure_prepend(total, height);
    } else {
        state.scroll.measure(total, height);
    }
    let end = total - state.scroll.offset();
    let start = end.saturating_sub(height);
    let banner_visible = banner_rows > 0 && start < banner_rows;
    let shown = start.min(head.len())..end.min(head.len());
    let mut lines: Vec<Line<'static>> = head
        .get(shown.clone())
        .map(<[Line<'static>]>::to_vec)
        .unwrap_or_default();
    let mut targets = vec![None; shown.len()];
    let rows = start.saturating_sub(head.len())..end.saturating_sub(head.len());
    renderer.append_view(&items, rows, &mut lines, &mut targets);
    (
        FullscreenTail {
            lines,
            targets,
            rows: total,
        },
        banner_visible,
    )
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
    let subagents = transcript::subagents(&state.tasks, state.active_session());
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

fn spawn_input(tx: UnboundedSender<Input>) {
    std::thread::spawn(move || {
        while !tx.is_closed() {
            let mut idle = false;
            let ready = {
                // Keep terminal query replies out of both poll and read.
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
                std::thread::sleep(Duration::from_millis(2));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hover {
    Agent(u16),
    Action(u16),
    Latest(Rect),
}

struct HoverMap<'a> {
    enabled: bool,
    latest: Option<Rect>,
    width: u16,
    agents: &'a [(u16, AgentHit)],
    breadcrumb: Option<u16>,
    click_top: u16,
    clicks: &'a [Option<transcript::Fold>],
}

impl HoverMap<'_> {
    fn resolve(&self, position: (u16, u16)) -> Option<Hover> {
        if !self.enabled {
            return None;
        }
        self.latest
            .filter(|area| area.contains(position.into()))
            .map(Hover::Latest)
            .or_else(|| {
                hover_target(
                    position,
                    self.width,
                    self.agents,
                    self.breadcrumb,
                    self.click_top,
                    self.clicks,
                )
            })
    }
}

fn move_hover(hover: &mut Option<(u16, u16)>, position: (u16, u16), map: &HoverMap<'_>) -> bool {
    if *hover == Some(position) {
        return false;
    }
    let before = (*hover).and_then(|pos| map.resolve(pos));
    *hover = Some(position);
    let after = map.resolve(position);
    before != after
}

fn latest_hit(view: Option<layout::Viewport>, below: usize, theme: Theme) -> Option<Rect> {
    layout::latest_area(view?.rule, below, theme)
}

fn hover_target(
    (column, row): (u16, u16),
    width: u16,
    agents: &[(u16, AgentHit)],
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
    let avail = rule_y.saturating_sub(area.y);
    if avail == 0 {
        return None;
    }
    let height = u16::try_from(rows).unwrap_or(1).min(avail);
    let y = rule_y - height;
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
) -> Vec<(u16, AgentHit)> {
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
            let entry = &panel.agents[index];
            if let Some(id) = entry.session_id.clone() {
                Some((row, AgentHit::Session(id)))
            } else if entry.kind == agents::RowKind::Shell {
                entry.task_id.clone().map(|id| (row, AgentHit::Shell(id)))
            } else {
                None
            }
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
                                let rows = dialog_height(80, height, live, agents, 0);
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
        let agents = vec![
            (2, AgentHit::Session("child".to_owned())),
            (3, AgentHit::Shell("bg-task".to_owned())),
        ];
        let clicks = vec![None, Some(transcript::Fold::Call("tool".to_owned()))];
        let target = |position| hover_target(position, 80, &agents, Some(4), 6, &clicks);
        assert_eq!(target((0, 2)), Some(Hover::Agent(2)));
        assert_eq!(target((0, 3)), Some(Hover::Agent(3)));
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
            .tasks
            .apply_task(&agent_task("scout", TaskStatus::Running, 1.0)?);
        let mut view = View::default();
        view.focus_agent(&agents::panel(&state), Some(0));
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
        view.focus_agent(&agents::panel(&state), Some(2));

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
        state.tasks.apply_task(&waiting);

        for (idx, task) in [
            (3, task_only),
            (2, agent_task("target", TaskStatus::Running, 2.0)?),
        ] {
            view.focus_agent(&agents::panel(&state), Some(idx));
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
    fn agent_hit_rows_follow_window_and_clipping() {
        let panel = agents::AgentPanel {
            agents: (0..10)
                .map(|i| agents::AgentRow {
                    kind: if i == 3 {
                        agents::RowKind::Shell
                    } else {
                        agents::RowKind::Agent
                    },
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
                    task_id: (i == 3).then(|| "shell_3".to_owned()),
                    log: None,
                    branch: String::new(),
                    current: false,
                })
                .collect(),
        };
        assert_eq!(
            agent_hits(&panel, None, None, Rect::new(0, 10, 80, 4), 10),
            vec![
                (10, AgentHit::Session("2".into())),
                (11, AgentHit::Shell("shell_3".into())),
                (12, AgentHit::Session("4".into())),
                (13, AgentHit::Session("5".into())),
            ]
        );
        assert_eq!(
            agent_hits(&panel, None, Some(0), Rect::new(0, 10, 80, 4), 10),
            vec![
                (10, AgentHit::Session("0".into())),
                (11, AgentHit::Session("1".into())),
                (12, AgentHit::Session("2".into())),
                (13, AgentHit::Shell("shell_3".into())),
            ]
        );
        assert!(agent_hits(&panel, None, None, Rect::new(0, 10, 80, 0), 0).is_empty());
        assert_eq!(
            agent_hits(&panel, Some(0), None, Rect::new(0, 10, 80, 2), 10),
            vec![
                (10, AgentHit::Session("0".into())),
                (11, AgentHit::Session("1".into())),
            ]
        );
    }

    #[test]
    fn mouse_move_skips_non_interactive_redraws_and_flags_target_transitions() {
        let agents = vec![(2, AgentHit::Session("child".to_owned()))];
        let clicks = vec![
            None,
            Some(transcript::Fold::Call("tool_a".to_owned())),
            Some(transcript::Fold::Call("tool_b".to_owned())),
        ];
        let latest_rect = Rect::new(30, 10, 12, 1);
        let map = HoverMap {
            enabled: true,
            latest: Some(latest_rect),
            width: 80,
            agents: &agents,
            breadcrumb: Some(4),
            click_top: 6,
            clicks: &clicks,
        };
        let mut hover = None;

        // Moving across empty space (`None -> None`) triggers no redraw.
        assert!(!move_hover(&mut hover, (1, 0), &map));
        assert!(!move_hover(&mut hover, (2, 0), &map));
        assert!(!move_hover(&mut hover, (10, 6), &map));
        // Duplicate cell is a no-op.
        assert!(!move_hover(&mut hover, (10, 6), &map));

        // Entering an interactive row (`None -> Some(Action(7))`) triggers a redraw.
        assert!(move_hover(&mut hover, (10, 7), &map));
        // Moving within the same hovered row (`Action(7) -> Action(7)`) does not.
        assert!(!move_hover(&mut hover, (25, 7), &map));

        // Switching targets (`Action(7) -> Action(8) -> Agent(2) -> Latest`) triggers redraws.
        assert!(move_hover(&mut hover, (25, 8), &map));
        assert!(move_hover(&mut hover, (4, 2), &map));
        assert!(!move_hover(&mut hover, (8, 2), &map));
        assert!(move_hover(&mut hover, (32, 10), &map));
        assert!(!move_hover(&mut hover, (38, 10), &map));

        // Leaving an interactive target (`Latest -> None`) triggers a redraw.
        assert!(move_hover(&mut hover, (0, 10), &map));
        assert!(!move_hover(&mut hover, (5, 10), &map));

        // When suppressed by a popup/overlay, all moves resolve to `None` and skip redraws.
        let suppressed = HoverMap {
            enabled: false,
            ..map
        };
        assert_eq!(suppressed.resolve((10, 7)), None);
        assert!(!move_hover(&mut hover, (10, 7), &suppressed));
        assert!(!move_hover(&mut hover, (25, 8), &suppressed));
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
    fn interactive_input_distinguishes_hover_moves_from_real_interaction() {
        assert!(!is_interactive_input(&Input::Mouse(Press::Move, 4, 5)));
        assert!(is_interactive_input(&Input::Mouse(Press::Down, 4, 5)));
        assert!(is_interactive_input(&Input::Mouse(Press::Drag, 4, 5)));
        assert!(is_interactive_input(&Input::Mouse(Press::Up, 4, 5)));
        assert!(is_interactive_input(&Input::Wheel(3, 4, 5)));
        assert!(is_interactive_input(&Input::Key(KeyEvent::new(
            event::KeyCode::Char('a'),
            event::KeyModifiers::NONE
        ))));
        assert!(is_interactive_input(&Input::Paste("hi".to_owned())));
        assert!(!is_interactive_input(&Input::Resize));
        assert!(is_interactive_input(&Input::Focus(true)));

        assert!(!is_user_action(&Input::Mouse(Press::Move, 4, 5)));
        assert!(!is_user_action(&Input::Resize));
        assert!(!is_user_action(&Input::Focus(false)));
        assert!(!is_user_action(&Input::Focus(true)));
        assert!(is_user_action(&Input::Mouse(Press::Down, 4, 5)));
        assert!(is_user_action(&Input::Wheel(-3, 4, 5)));
        assert!(is_user_action(&Input::Paste("hi".to_owned())));
        assert!(is_user_action(&Input::Key(KeyEvent::new(
            event::KeyCode::Char('a'),
            event::KeyModifiers::NONE
        ))));
    }
}
