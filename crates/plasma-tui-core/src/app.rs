//! The complete client state.
//!
//! Everything the renderer needs is reachable from [`AppState`]. Sub-states
//! own one concern each so the reducer mutates the narrowest field it can and
//! the renderer reads derived views instead of assembling facts itself.

use crate::composer::Composer;
use crate::config::Config;
use crate::overlay::Overlays;
use crate::scroll::TranscriptScroll;
use crate::session::Sessions;
use crate::transcript::{Block, Emission, Shape, Transcript};
use crate::workflow::{WorkflowState, is_resumed_attachment};
use plasma_protocol::{
    AclpInfo, AgentInfo, CommandInfo, FileEntry, FormAnswer, FormField, FormInfo, FormOption,
    FormValue, IntegrationInfo, LocationInfo, McpServer, ModelInfo, PermissionReply,
    PermissionRequest, ReferenceInfo, SkillInfo, StemInfo,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Up to this many event IDs are remembered for duplicate suppression.
const SEEN_EVENT_LIMIT: usize = 4096;

/// What the event stream is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
}

/// Connection state, the client clock and duplicate-event suppression.
///
/// `now` advances only while the stream is connected, so elapsed timers stop
/// the moment the connection drops and never catch up on a missed interval.
#[derive(Debug, Clone)]
pub struct Connection {
    status: ConnectionStatus,
    attempt: u32,
    error: Option<String>,
    now: f64,
    frozen_at: Option<f64>,
    connected_once: bool,
    seen: SeenEvents,
    resync_pending: bool,
    invalid_known_payload: bool,
    resynced_at: Option<f64>,
    read_retries: u32,
    read_failed_at: f64,
    reread_at: Option<f64>,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            status: ConnectionStatus::Disconnected,
            attempt: 0,
            error: None,
            now: 0.0,
            frozen_at: None,
            connected_once: false,
            seen: SeenEvents::default(),
            resync_pending: false,
            invalid_known_payload: false,
            resynced_at: None,
            read_retries: 0,
            read_failed_at: 0.0,
            reread_at: None,
        }
    }
}

impl Connection {
    pub fn status(&self) -> ConnectionStatus {
        self.status
    }

    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn now(&self) -> f64 {
        self.now
    }

    pub fn frozen_at(&self) -> Option<f64> {
        self.frozen_at
    }

    pub fn is_connected(&self) -> bool {
        self.status == ConnectionStatus::Connected
    }

    pub fn connected_once(&self) -> bool {
        self.connected_once
    }

    /// Advance the clock. A disconnected client ignores ticks, which freezes
    /// every elapsed timer derived from `now`.
    pub(crate) fn tick(&mut self, now: f64) {
        if self.status == ConnectionStatus::Connected {
            self.now = now;
        }
    }

    /// Enter the connected state. Returns whether this was a new connection,
    /// which is when the caller refetches volatile state; a duplicate
    /// `server.connected`/connection message is a no-op.
    pub(crate) fn connect(&mut self) -> bool {
        let was_connected = self.status == ConnectionStatus::Connected;
        self.status = ConnectionStatus::Connected;
        self.attempt = 0;
        self.error = None;
        self.frozen_at = None;
        self.connected_once = true;
        if !was_connected {
            self.resync_pending = false;
            self.invalid_known_payload = false;
            self.read_retries = 0;
            self.reread_at = None;
            self.seen.forget_live();
        }
        !was_connected
    }

    /// Enter a disconnected state. Returns whether the stream had been live,
    /// which is when one notice is warranted.
    pub(crate) fn disconnect(
        &mut self,
        status: ConnectionStatus,
        attempt: u32,
        error: Option<String>,
    ) -> bool {
        let was_connected = self.status == ConnectionStatus::Connected;
        if was_connected {
            self.frozen_at = Some(self.now);
        }
        self.status = status;
        self.attempt = attempt;
        self.error = error;
        was_connected
    }

    pub(crate) fn shutdown(&mut self) {
        if self.status == ConnectionStatus::Connected {
            self.frozen_at = Some(self.now);
        }
        self.status = ConnectionStatus::Disconnected;
        self.attempt = 0;
        self.error = None;
    }

    /// Remember an event ID. Returns false for a duplicate that must be ignored.
    pub(crate) fn record_event(&mut self, event_id: &str, durable: bool) -> bool {
        self.seen.insert(event_id, durable)
    }

    /// Note that an event was lost, so retained history needs a resync.
    pub(crate) fn lose_event(&mut self) {
        self.resync_pending = true;
    }

    /// Whether a known event failed payload decoding on the open connection.
    pub fn invalid_known_payload(&self) -> bool {
        self.invalid_known_payload
    }

    pub(crate) fn lose_invalid_known_payload(&mut self) {
        self.lose_event();
        self.invalid_known_payload |= self.is_connected();
    }

    /// Whether a pending resync runs now. Live streams resync at most once per
    /// `RESYNC_INTERVAL_MS`, so a run of junk frames never becomes a refetch
    /// loop; a deferred one runs on a later tick.
    pub(crate) fn take_resync(&mut self) -> bool {
        if !self.resync_pending
            || self.status != ConnectionStatus::Connected
            || self
                .resynced_at
                .is_some_and(|at| self.now - at < RESYNC_INTERVAL_MS)
        {
            return false;
        }
        self.resync_pending = false;
        self.resynced_at = Some(self.now);
        self.reread_at = None;
        true
    }

    /// Note that a background read failed on the transport. One reread is
    /// scheduled after a delay that doubles with each failure in a row, at
    /// most `READ_RETRY_LIMIT` times; a failure `READ_RETRY_RESET_MS` after
    /// the last starts over. A dropped stream rereads on reconnect instead.
    pub(crate) fn lose_read(&mut self) {
        if self.status != ConnectionStatus::Connected || self.reread_at.is_some() {
            return;
        }
        if self.now - self.read_failed_at >= READ_RETRY_RESET_MS {
            self.read_retries = 0;
        }
        if self.read_retries >= READ_RETRY_LIMIT {
            return;
        }
        self.reread_at = Some(self.now + READ_RETRY_BASE_MS * f64::from(1u32 << self.read_retries));
        self.read_retries += 1;
        self.read_failed_at = self.now;
    }

    pub(crate) fn take_reread(&mut self) -> bool {
        if self.status != ConnectionStatus::Connected
            || self.reread_at.is_none_or(|at| self.now < at)
        {
            return false;
        }
        self.reread_at = None;
        true
    }
}

const RESYNC_INTERVAL_MS: f64 = 1000.0;
const READ_RETRY_LIMIT: u32 = 5;
const READ_RETRY_BASE_MS: f64 = 1000.0;
const READ_RETRY_RESET_MS: f64 = 60_000.0;

/// Durable IDs are persisted and never repeat. Live IDs count from 1 in every
/// server process, so a new connection forgets them.
#[derive(Debug, Clone, Default)]
struct SeenEvents {
    order: VecDeque<(String, bool)>,
    ids: BTreeSet<String>,
}

impl SeenEvents {
    fn insert(&mut self, event_id: &str, durable: bool) -> bool {
        if !self.ids.insert(event_id.to_string()) {
            return false;
        }
        self.order.push_back((event_id.to_string(), durable));
        if self.order.len() <= SEEN_EVENT_LIMIT {
            return true;
        }
        if let Some((expired, _)) = self.order.pop_front() {
            self.ids.remove(&expired);
        }
        true
    }

    fn forget_live(&mut self) {
        let ids = &mut self.ids;
        self.order.retain(|(id, durable)| {
            if !durable {
                ids.remove(id);
            }
            *durable
        });
    }
}

/// The location this client is attached to and its configuration.
#[derive(Debug, Clone, Default)]
pub struct LocationState {
    pub info: Option<LocationInfo>,
    pub config: Config,
    /// The checked-out branch from `vcs.get`, when the location has one.
    pub branch: Option<String>,
    /// The directory last requested to follow the active session, so a
    /// server that reports it differently is not asked again.
    pub synced: Option<String>,
}

impl LocationState {
    pub fn directory(&self) -> Option<&str> {
        self.info.as_ref().map(|info| info.directory.as_str())
    }
}

/// The answer being typed into one form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormInput {
    values: BTreeMap<String, String>,
    /// The chosen values of each multiselect, kept as a list because an
    /// option value can contain any character, a comma included.
    picks: BTreeMap<String, Vec<String>>,
    focus: usize,
    /// The highlighted option of the focused field, for fields with options.
    option: usize,
    error: Option<String>,
}

impl FormInput {
    fn for_form(form: &FormInfo) -> Self {
        let values = form
            .fields
            .iter()
            .filter(|field| !field_hidden(field))
            .map(|field| (field.key().to_string(), field_default(field)))
            .collect();
        let picks = form
            .fields
            .iter()
            .filter_map(|field| match field {
                FormField::Multiselect { key, default, .. } if !field_hidden(field) => {
                    Some((key.clone(), default.clone()))
                }
                _ => None,
            })
            .collect();
        let mut input = Self {
            values,
            picks,
            focus: 0,
            option: 0,
            error: None,
        };
        input.option = visible_fields(form)
            .first()
            .map_or(0, |field| input.selected_option(field));
        input
    }

    /// The option index the field's current value names, or the first one.
    fn selected_option(&self, field: &FormField) -> usize {
        let first = match field {
            FormField::Multiselect { .. } => self.picks(field.key()).first(),
            _ => self.values.get(field.key()),
        };
        let options = field_options(field);
        options
            .iter()
            .position(|option| Some(&option.value) == first)
            .unwrap_or(match first {
                Some(value) if typable(field) && !value.is_empty() => options.len(),
                _ => 0,
            })
    }

    pub fn value(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// The chosen values of a multiselect, options in declared order first.
    pub fn picks(&self, key: &str) -> &[String] {
        self.picks.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn focus(&self) -> usize {
        self.focus
    }

    /// The highlighted option of the focused field.
    pub fn option(&self) -> usize {
        self.option
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }
}

/// Pending interactive requests in arrival order.
///
/// The first permission and the first form own the request zone; resolving one
/// reveals the next without reordering the queue. `scroll` moves the visible
/// window without changing which request receives the answer.
#[derive(Debug, Clone, Default)]
pub struct Requests {
    generation: u64,
    pub(crate) pending_permissions: BTreeMap<String, u64>,
    pub(crate) pending_forms: BTreeMap<String, u64>,
    permissions: Vec<PermissionRequest>,
    forms: Vec<FormInfo>,
    inputs: BTreeMap<String, FormInput>,
    open: Option<String>,
    scroll: usize,
}

fn meta<'a>(form: &'a FormInfo, key: &str) -> Option<&'a serde_json::Value> {
    form.metadata.as_ref()?.get(key)
}

pub fn is_question(form: &FormInfo) -> bool {
    meta(form, "kind").and_then(serde_json::Value::as_str) == Some("question")
}

pub fn is_posted(form: &FormInfo) -> bool {
    is_question(form) && meta(form, "blocking").and_then(serde_json::Value::as_bool) == Some(false)
}

pub fn is_stale(form: &FormInfo) -> bool {
    meta(form, "status").and_then(serde_json::Value::as_str) == Some("expired")
}

impl Requests {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn invalidate_reads(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn permissions(&self) -> &[PermissionRequest] {
        &self.permissions
    }

    pub fn forms(&self) -> &[FormInfo] {
        &self.forms
    }

    pub fn permission_head(&self) -> Option<&PermissionRequest> {
        self.permissions.first()
    }

    pub fn form_head(&self) -> Option<&FormInfo> {
        self.forms.first()
    }

    /// The first permission raised by any session in `scope`, in arrival
    /// order: the active session and its descendants.
    pub fn permission_in(&self, scope: &[String]) -> Option<&PermissionRequest> {
        self.permissions
            .iter()
            .find(|request| scope.contains(&request.session_id))
    }

    /// The first form raised by any session in `scope`, in arrival order.
    pub fn form_in(&self, scope: &[String]) -> Option<&FormInfo> {
        let pulled = self
            .open
            .as_deref()
            .and_then(|id| self.forms.iter().find(|form| form.id == id));
        pulled.or_else(|| {
            self.forms
                .iter()
                .find(|form| scope.contains(&form.session_id) && !is_posted(form))
        })
    }

    pub fn posted(&self) -> impl Iterator<Item = &FormInfo> {
        self.forms.iter().filter(|form| is_posted(form))
    }

    pub fn opened(&self) -> Option<&str> {
        self.open.as_deref()
    }

    pub fn open_question(&mut self, form_id: &str) -> bool {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return false;
        };
        if is_stale(form) {
            return false;
        }
        self.open = Some(form_id.to_string());
        true
    }

    pub fn close_open(&mut self) {
        self.open = None;
    }

    pub fn pending_for(&self, session_id: &str) -> usize {
        self.permissions
            .iter()
            .filter(|request| request.session_id == session_id)
            .count()
            + self
                .forms
                .iter()
                .filter(|form| form.session_id == session_id && !is_posted(form))
                .count()
    }

    /// Every session with a queued permission or form.
    pub fn sessions(&self) -> BTreeSet<&str> {
        self.permissions
            .iter()
            .map(|request| request.session_id.as_str())
            .chain(self.forms.iter().map(|form| form.session_id.as_str()))
            .collect()
    }

    /// The visible window into the request queue.
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Scroll the request zone. The answer target never moves with it.
    pub fn scroll_by(&mut self, delta: isize, total_rows: usize) {
        let max = total_rows.saturating_sub(1);
        let next = if delta < 0 {
            self.scroll.saturating_sub(delta.unsigned_abs())
        } else {
            self.scroll.saturating_add(delta.unsigned_abs())
        };
        self.scroll = next.min(max);
    }

    pub fn reset_scroll(&mut self) {
        self.scroll = 0;
    }

    /// Queue a permission request. The same ID is only queued once.
    pub fn queue_permission(&mut self, request: PermissionRequest) {
        self.generation = self.generation.wrapping_add(1);
        if self
            .permissions
            .iter()
            .any(|queued| queued.id == request.id)
        {
            return;
        }
        self.permissions.push(request);
    }

    /// Queue a form and prepare its editable answer. A known ID is ignored.
    pub fn queue_form(&mut self, form: FormInfo) {
        self.generation = self.generation.wrapping_add(1);
        if self.forms.iter().any(|queued| queued.id == form.id) {
            return;
        }
        self.inputs
            .entry(form.id.clone())
            .or_insert_with(|| FormInput::for_form(&form));
        self.forms.push(form);
    }

    pub fn resolve_permission(&mut self, request_id: &str) -> Option<PermissionRequest> {
        self.generation = self.generation.wrapping_add(1);
        let index = self
            .permissions
            .iter()
            .position(|request| request.id == request_id)?;
        Some(self.permissions.remove(index))
    }

    pub fn resolve_form(&mut self, form_id: &str) -> Option<FormInfo> {
        self.generation = self.generation.wrapping_add(1);
        let index = self.forms.iter().position(|form| form.id == form_id)?;
        self.inputs.remove(form_id);
        if self.open.as_deref() == Some(form_id) {
            self.open = None;
        }
        Some(self.forms.remove(index))
    }

    pub fn form_input(&self, form_id: &str) -> Option<&FormInput> {
        self.inputs.get(form_id)
    }

    pub fn form_input_mut(&mut self, form_id: &str) -> Option<&mut FormInput> {
        self.inputs.get_mut(form_id)
    }

    /// Move the form's focus one visible field forward or backward.
    pub fn focus_form(&mut self, form_id: &str, delta: isize) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let count = fields.len();
        let Some(input) = self.inputs.get_mut(form_id) else {
            return;
        };
        if count == 0 {
            input.focus = 0;
            return;
        }
        let current = input.focus.min(count - 1);
        let next = if delta < 0 {
            (current + count - delta.unsigned_abs() % count) % count
        } else {
            (current + delta.unsigned_abs()) % count
        };
        input.focus = next;
        input.option = input.selected_option(fields[next]);
    }

    /// Move the highlighted choice of the focused field. A single choice or a
    /// yes/no selects the choice it lands on; a multiselect only moves.
    pub fn move_form_option(&mut self, form_id: &str, delta: isize) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(input) = self.inputs.get_mut(form_id) else {
            return;
        };
        let Some(field) = fields.get(input.focus) else {
            return;
        };
        let choices = field_choices(field);
        if choices.is_empty() {
            return;
        }
        let count = choices.len() + usize::from(typable(field));
        let current = input.option.min(count - 1);
        input.option = if delta < 0 {
            (current + count - delta.unsigned_abs() % count) % count
        } else {
            (current + delta.unsigned_abs()) % count
        };
        if matches!(field, FormField::String { .. } | FormField::Boolean { .. })
            && let Some(buffer) = input.values.get_mut(field.key())
        {
            *buffer = choices
                .get(input.option)
                .map(|choice| choice.0.clone())
                .unwrap_or_default();
            input.error = None;
        }
    }

    /// Enter on a single choice or a yes/no that nothing was picked for yet:
    /// take the highlighted choice. A typed answer is kept.
    pub fn pick_form_option(&mut self, form_id: &str) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(input) = self.inputs.get_mut(form_id) else {
            return;
        };
        let Some(field) = fields.get(input.focus) else {
            return;
        };
        if !matches!(field, FormField::String { .. } | FormField::Boolean { .. })
            || typing_custom(input, field)
        {
            return;
        }
        let choices = field_choices(field);
        if let Some((value, _)) = choices.get(input.option.min(choices.len().saturating_sub(1)))
            && let Some(buffer) = input.values.get_mut(field.key())
            && buffer.is_empty()
        {
            *buffer = value.clone();
            input.error = None;
        }
    }

    pub fn focused_field(&self, form_id: &str) -> Option<&FormField> {
        let form = self.forms.iter().find(|form| form.id == form_id)?;
        let focus = self.inputs.get(form_id).map_or(0, FormInput::focus);
        visible_fields(form).get(focus).copied()
    }

    /// Whether the focus is on the form's last visible field.
    pub fn form_at_last(&self, form_id: &str) -> bool {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return true;
        };
        let focus = self.inputs.get(form_id).map_or(0, FormInput::focus);
        focus + 1 >= visible_fields(form).len()
    }

    /// Insert a character into the focused form field.
    pub fn insert_form(&mut self, form_id: &str, value: char) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(field) = fields.get(self.inputs.get(form_id).map_or(0, FormInput::focus)) else {
            return;
        };
        if matches!(
            field,
            FormField::Boolean { .. } | FormField::External { .. } | FormField::Multiselect { .. }
        ) {
            return;
        }
        if let FormField::String {
            options,
            custom: Some(false),
            ..
        } = field
            && !options.is_empty()
        {
            return;
        }
        let picked = field_options(field)
            .iter()
            .map(|option| option.value.clone())
            .collect::<Vec<_>>();
        let single = matches!(field, FormField::String { .. });
        let key = field.key().to_string();
        if let Some(input) = self.inputs.get_mut(form_id)
            && let Some(buffer) = input.values.get_mut(&key)
        {
            // Typing over a picked option starts a custom answer.
            if single && picked.contains(buffer) {
                buffer.clear();
            }
            buffer.push(value);
            if single && !picked.is_empty() {
                input.option = picked.len();
            }
            input.error = None;
        }
    }

    /// Delete the last character of the focused form field.
    pub fn backspace_form(&mut self, form_id: &str) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(field) = fields.get(self.inputs.get(form_id).map_or(0, FormInput::focus)) else {
            return;
        };
        if matches!(
            field,
            FormField::Boolean { .. } | FormField::External { .. } | FormField::Multiselect { .. }
        ) {
            return;
        }
        let key = field.key().to_string();
        if let Some(input) = self.inputs.get_mut(form_id)
            && let Some(buffer) = input.values.get_mut(&key)
        {
            buffer.pop();
            input.error = None;
        }
    }

    /// The space key on the focused field: toggle a boolean, pick or cycle
    /// the option of a single choice, add or remove the highlighted option of
    /// a multiselect, and type a space into free text.
    pub fn toggle_form(&mut self, form_id: &str) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(field) = fields.get(self.inputs.get(form_id).map_or(0, FormInput::focus)) else {
            return;
        };
        let key = field.key().to_string();
        let Some(input) = self.inputs.get_mut(form_id) else {
            return;
        };
        if let FormField::Multiselect { options, .. } = field {
            let Some(option) = options.get(input.option) else {
                return;
            };
            let mut chosen = input.picks.remove(&key).unwrap_or_default();
            match chosen.iter().position(|value| *value == option.value) {
                Some(index) => {
                    chosen.remove(index);
                }
                None => chosen.push(option.value.clone()),
            }
            // Options keep their declared order; values outside them follow.
            let ordered = options
                .iter()
                .filter(|option| chosen.contains(&option.value))
                .map(|option| option.value.clone())
                .chain(
                    chosen
                        .iter()
                        .filter(|value| !options.iter().any(|option| option.value == **value))
                        .cloned(),
                )
                .collect();
            input.picks.insert(key, ordered);
            input.error = None;
            return;
        }
        let Some(buffer) = input.values.get_mut(&key) else {
            return;
        };
        match field {
            FormField::Boolean { .. } => {
                *buffer = if buffer == "true" { "false" } else { "true" }.to_string();
                input.error = None;
            }
            FormField::String { options, .. }
                if input.option < options.len()
                    && (buffer.is_empty()
                        || options.iter().any(|option| option.value == *buffer)) =>
            {
                let current = input.option.min(options.len() - 1);
                if options[current].value == *buffer {
                    input.option = (current + 1) % options.len();
                } else {
                    input.option = current;
                }
                *buffer = options[input.option].value.clone();
                input.error = None;
            }
            FormField::Multiselect { .. } | FormField::External { .. } => {}
            _ => self.insert_form(form_id, ' '),
        }
    }

    /// Pick the `number`th choice (counted from one) of the focused field: a
    /// boolean's yes or no, a single choice's option, or a multiselect option
    /// to toggle. False when the field offers no such choice, so the caller
    /// can treat the key as typed text instead.
    pub fn choose_form(&mut self, form_id: &str, number: usize) -> bool {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return false;
        };
        let fields = visible_fields(form);
        let Some(input) = self.inputs.get_mut(form_id) else {
            return false;
        };
        let Some(field) = fields.get(input.focus) else {
            return false;
        };
        if typing_custom(input, field) {
            return false;
        }
        let choices = field_choices(field);
        let Some(index) = number.checked_sub(1).filter(|index| *index < choices.len()) else {
            return false;
        };
        input.option = index;
        input.error = None;
        if matches!(field, FormField::Multiselect { .. }) {
            self.toggle_form(form_id);
            return true;
        }
        if let Some(buffer) = input.values.get_mut(field.key()) {
            *buffer = choices[index].0.clone();
        }
        true
    }

    /// Whether the focused field holds a typed answer that names none of its
    /// options, so a digit is part of that answer rather than a pick.
    pub fn form_typing(&self, form_id: &str) -> bool {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return false;
        };
        let Some(input) = self.inputs.get(form_id) else {
            return false;
        };
        visible_fields(form)
            .get(input.focus)
            .is_some_and(|field| typing_custom(input, field))
    }

    /// How many numbered choices the focused field offers.
    pub fn form_choices(&self, form_id: &str) -> usize {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return 0;
        };
        let focus = self.inputs.get(form_id).map_or(0, FormInput::focus);
        visible_fields(form)
            .get(focus)
            .map_or(0, |field| field_choices(field).len())
    }

    /// Whether the form is one question answered by one pick, so choosing
    /// an option can submit it at once.
    pub fn form_single_choice(&self, form_id: &str) -> bool {
        self.forms
            .iter()
            .find(|form| form.id == form_id)
            .is_some_and(|form| match visible_fields(form).as_slice() {
                [FormField::Boolean { .. }] => true,
                [FormField::String { options, .. }] => !options.is_empty(),
                _ => false,
            })
    }

    /// Validate and convert the typed answer. An empty required field is an
    /// error, never an empty submission.
    pub fn form_answer(&self, form_id: &str) -> Result<FormAnswer, String> {
        let form = self
            .forms
            .iter()
            .find(|form| form.id == form_id)
            .ok_or_else(|| "the form is no longer pending".to_string())?;
        let input = self
            .inputs
            .get(form_id)
            .ok_or_else(|| "the form has no answer buffer".to_string())?;
        let mut answer = FormAnswer::new();
        for (index, field) in visible_fields(form).into_iter().enumerate() {
            let value = input.values.get(field.key()).cloned().unwrap_or_default();
            // Enter on a choice the operator has not picked takes the option
            // the arrow points at, as the focused field draws it.
            let value = match field {
                FormField::String { options, .. } if index == input.focus && value.is_empty() => {
                    options
                        .get(input.option)
                        .map_or(value, |option| option.value.clone())
                }
                _ => value,
            };
            match field {
                FormField::String { required, .. } => {
                    if required.unwrap_or(false) && value.trim().is_empty() {
                        return Err(required_message(field));
                    }
                    if !value.trim().is_empty() {
                        answer.insert(field.key().to_string(), FormValue::String(value));
                    }
                }
                FormField::Number { required, .. } => {
                    if required.unwrap_or(false) && value.trim().is_empty() {
                        return Err(required_message(field));
                    }
                    if !value.trim().is_empty() {
                        let parsed = value
                            .trim()
                            .parse::<f64>()
                            .map_err(|_| format!("{} must be a number", field_label(field)))?;
                        answer.insert(field.key().to_string(), FormValue::Number(parsed));
                    }
                }
                FormField::Integer { required, .. } => {
                    if required.unwrap_or(false) && value.trim().is_empty() {
                        return Err(required_message(field));
                    }
                    if !value.trim().is_empty() {
                        let parsed = value.trim().parse::<i64>().map_err(|_| {
                            format!("{} must be a whole number", field_label(field))
                        })?;
                        #[allow(clippy::cast_precision_loss)]
                        answer.insert(field.key().to_string(), FormValue::Number(parsed as f64));
                    }
                }
                FormField::Boolean { .. } => {
                    answer.insert(field.key().to_string(), FormValue::Boolean(value == "true"));
                }
                FormField::Multiselect { required, .. } => {
                    let values = input.picks(field.key()).to_vec();
                    if required.unwrap_or(false) && values.is_empty() {
                        return Err(required_message(field));
                    }
                    if !values.is_empty() {
                        answer.insert(field.key().to_string(), FormValue::Strings(values));
                    }
                }
                FormField::External { .. } => {}
            }
        }
        if answer.is_empty()
            && visible_fields(form)
                .iter()
                .any(|field| !matches!(field, FormField::External { .. }))
        {
            return Err("answer at least one question or press esc".to_string());
        }
        Ok(answer)
    }

    /// Replace one session's permissions without disturbing other sessions.
    pub fn replace_permissions(&mut self, session_id: &str, requests: Vec<PermissionRequest>) {
        let generation = self.generation;
        self.permissions
            .retain(|request| request.session_id != session_id);
        for request in requests {
            self.queue_permission(request);
        }
        self.generation = generation;
    }

    /// Replace one session's forms without disturbing other owners.
    pub fn replace_forms(&mut self, session_id: &str, forms: Vec<FormInfo>) {
        let generation = self.generation;
        let keep: Vec<&str> = forms.iter().map(|form| form.id.as_str()).collect();
        let gone: Vec<String> = self
            .forms
            .iter()
            .filter(|form| form.session_id == session_id && !keep.contains(&form.id.as_str()))
            .map(|form| form.id.clone())
            .collect();
        self.forms.retain(|form| form.session_id != session_id);
        for id in &gone {
            self.inputs.remove(id);
        }
        if self.open.as_ref().is_some_and(|id| gone.contains(id)) {
            self.open = None;
        }
        for form in forms {
            self.queue_form(form);
        }
        self.generation = generation;
    }

    pub fn replace_questions(&mut self, questions: Vec<FormInfo>) {
        let generation = self.generation;
        let keep: Vec<&str> = questions.iter().map(|form| form.id.as_str()).collect();
        let gone: Vec<String> = self
            .forms
            .iter()
            .filter(|form| is_question(form) && !keep.contains(&form.id.as_str()))
            .map(|form| form.id.clone())
            .collect();
        for id in &gone {
            self.resolve_form(id);
        }
        for form in questions {
            match self.forms.iter_mut().find(|queued| queued.id == form.id) {
                Some(queued) => *queued = form,
                None => self.queue_form(form),
            }
        }
        self.generation = generation;
    }

    pub fn clear(&mut self) {
        self.permissions.clear();
        self.forms.clear();
        self.inputs.clear();
        self.open = None;
        self.scroll = 0;
    }
}

fn typing_custom(input: &FormInput, field: &FormField) -> bool {
    let FormField::String { options, .. } = field else {
        return false;
    };
    let value = input.values.get(field.key()).map_or("", String::as_str);
    !options.is_empty()
        && (input.option >= options.len()
            || (!value.is_empty() && !options.iter().any(|option| option.value == value)))
}

/// Whether a choice field also takes a typed answer, offered as a last row.
pub fn typable(field: &FormField) -> bool {
    matches!(field, FormField::String { options, custom, .. } if !options.is_empty() && *custom != Some(false))
}

/// The visible fields of a form, in display order.
pub fn visible_fields(form: &FormInfo) -> Vec<&FormField> {
    form.fields
        .iter()
        .filter(|field| !field_hidden(field))
        .collect()
}

/// The options a field offers: a single choice or a multiselect.
pub fn field_options(field: &FormField) -> &[FormOption] {
    match field {
        FormField::String { options, .. } | FormField::Multiselect { options, .. } => options,
        _ => &[],
    }
}

/// The numbered choices a field offers as `(value, label)`: a boolean's yes
/// and no, or a choice field's options. Free text offers none.
pub fn field_choices(field: &FormField) -> Vec<(String, String)> {
    match field {
        FormField::Boolean { .. } => vec![
            ("true".to_string(), "yes".to_string()),
            ("false".to_string(), "no".to_string()),
        ],
        field => field_options(field)
            .iter()
            .map(|option| (option.value.clone(), option.label.clone()))
            .collect(),
    }
}

/// Whether a form field is hidden from the operator.
pub fn field_hidden(field: &FormField) -> bool {
    match field {
        FormField::String { hidden, .. }
        | FormField::Number { hidden, .. }
        | FormField::Integer { hidden, .. }
        | FormField::Boolean { hidden, .. }
        | FormField::Multiselect { hidden, .. } => hidden.unwrap_or(false),
        FormField::External { .. } => false,
    }
}

/// The label a form field is shown with.
pub fn field_label(field: &FormField) -> String {
    let key = field.key().to_string();
    match field {
        FormField::String { title, .. }
        | FormField::Number { title, .. }
        | FormField::Integer { title, .. }
        | FormField::Boolean { title, .. }
        | FormField::Multiselect { title, .. }
        | FormField::External { title, .. } => title.clone().unwrap_or(key),
    }
}

/// The decision recorded for one answered permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerKind {
    Once,
    Always,
    Rejected,
}

impl From<PermissionReply> for AnswerKind {
    fn from(reply: PermissionReply) -> Self {
        match reply {
            PermissionReply::Once => Self::Once,
            PermissionReply::Always => Self::Always,
            PermissionReply::Reject => Self::Rejected,
        }
    }
}

impl AnswerKind {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Once => "allowed once",
            Self::Always => "allowed always",
            Self::Rejected => "rejected",
        }
    }
}

fn field_default(field: &FormField) -> String {
    match field {
        FormField::String {
            default,
            options,
            custom,
            ..
        } => default
            .clone()
            .or_else(|| {
                if custom.unwrap_or(false) {
                    return None;
                }
                options.first().map(|option| option.value.clone())
            })
            .unwrap_or_default(),
        FormField::Number { default, .. } | FormField::Integer { default, .. } => {
            default.as_ref().map(number_text).unwrap_or_default()
        }
        FormField::Boolean { default, .. } => {
            if default.unwrap_or(false) {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        FormField::Multiselect { .. } | FormField::External { .. } => String::new(),
    }
}

fn number_text(number: &plasma_protocol::FormNumber) -> String {
    match number {
        plasma_protocol::FormNumber::Finite(value) => value.to_string(),
        plasma_protocol::FormNumber::Unbounded(value) => value.clone(),
    }
}

fn required_message(field: &FormField) -> String {
    format!("{} is required", field_label(field))
}

/// A value read once from the server and refreshed on request.
#[derive(Debug, Clone)]
pub struct Loaded<T> {
    pub items: Vec<T>,
    pub loaded: bool,
    pub loading: bool,
    pub error: Option<String>,
}

impl<T> Default for Loaded<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            loaded: false,
            loading: false,
            error: None,
        }
    }
}

impl<T> Loaded<T> {
    /// Mark a read as in flight, clearing a previous error.
    pub fn begin(&mut self) {
        self.loading = true;
        self.error = None;
    }

    /// Apply a successful read.
    pub fn succeed(&mut self, items: Vec<T>) {
        self.items = items;
        self.loaded = true;
        self.loading = false;
        self.error = None;
    }

    /// Record a failed read without dropping the last known items.
    pub fn fail(&mut self, error: String) {
        self.loading = false;
        self.error = Some(error);
    }
}

/// One catalogue a read can target, so a failure reaches the right overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogPart {
    Sessions,
    Models,
    Agents,
    Commands,
    References,
    Workflows,
    Skills,
    Mcp,
    Aclp,
    Stems,
    Integrations,
}

impl CatalogPart {
    /// The overlay this catalogue feeds.
    pub fn overlay(self) -> crate::overlay::Overlay {
        match self {
            Self::Sessions => crate::overlay::Overlay::Sessions,
            Self::Models => crate::overlay::Overlay::Models,
            Self::Skills => crate::overlay::Overlay::Skills,
            Self::Mcp => crate::overlay::Overlay::Mcp,
            Self::Aclp => crate::overlay::Overlay::Aclp,
            Self::Stems => crate::overlay::Overlay::Stems,
            Self::Integrations => crate::overlay::Overlay::Connect,
            Self::Commands | Self::Agents | Self::References => crate::overlay::Overlay::Palette,
            Self::Workflows => crate::overlay::Overlay::Workflows,
        }
    }
}

/// The server-owned catalogues the composer overlays read.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub models: Loaded<ModelInfo>,
    pub agents: Loaded<AgentInfo>,
    pub commands: Loaded<CommandInfo>,
    pub references: Loaded<ReferenceInfo>,
    pub skills: Loaded<SkillInfo>,
    pub mcp: Loaded<McpServer>,
    pub aclp: Loaded<AclpInfo>,
    pub stems: Loaded<StemInfo>,
    pub integrations: Loaded<IntegrationInfo>,
    pub files: FileMatches,
}

/// The newest `fs.find` answer for the `@` popup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileMatches {
    /// The newest query sent to `fs.find`. Searches run concurrently, so an
    /// answer to any other query arrived late and is dropped.
    pub requested: Option<String>,
    pub query: String,
    /// The directory the entry paths are relative to.
    pub directory: Option<String>,
    pub entries: Vec<FileEntry>,
}

/// The operations the server answers with 404, [`plasma_protocol::UNSUPPORTED`]
/// by default. What only calls them is hidden or refused with one notice.
#[derive(Debug, Clone, Copy)]
pub struct Unsupported(pub &'static [&'static str]);

impl Default for Unsupported {
    fn default() -> Self {
        Self(plasma_protocol::UNSUPPORTED)
    }
}

impl Unsupported {
    pub fn blocks(self, operation: &str) -> bool {
        self.0.contains(&operation)
    }
}

/// The whole client state.
#[derive(Debug, Clone, Default)]
pub struct AppState {
    pub connection: Connection,
    pub unsupported: Unsupported,
    pub location: LocationState,
    pub system_stats: Option<(String, crate::footer::SystemStats, f64)>,
    /// What the server reports as low, such as `disk low: 3.1 GiB free`.
    pub resources: Vec<String>,
    pub sessions: Sessions,
    pub active_session: Option<String>,
    /// The home row Enter opens; shown only while the draft is empty.
    /// `/home` asked for the home; a fresh launch shows the plain new session.
    pub home_on: bool,
    pub home_sel: Option<crate::home::Selected>,
    pub suggestion_turn: Option<(String, u64)>,
    pub suggestion: Option<String>,
    pub transcript: Transcript,
    pub search: Option<crate::search::Search>,
    /// Quiet mode hides the notes of successful background tasks. Display
    /// only: the events, the tasks and every request stay as they are.
    pub quiet: bool,
    /// Where the fullscreen view was before each search jump; `/return` pops.
    pub reading: crate::search::Back,
    /// A scroll the next fullscreen draw applies.
    pub jump: Option<crate::search::Jump>,
    pub composer: Composer,
    pub catalog: Catalog,
    pub inspect_context: Option<(String, Result<plasma_protocol::ContextBreakdown, String>)>,
    pub inspect_tools: Option<(String, Result<plasma_protocol::ToolsInfo, String>)>,
    /// `[skills]` as the server runs it, once `/settings` has read it.
    pub skill_settings: Option<plasma_protocol::SkillSettings>,
    /// When the open `/stem` list was last reread, in the clock's milliseconds.
    pub stem_polled: f64,
    pub overlays: Overlays,
    pub requests: Requests,
    pub workflow: WorkflowState,
    /// The first prompt of a session create that is still in flight. A submit
    /// while it is set is ignored, so one Enter creates one session.
    pub creating: Option<String>,
    pub creating_intent: Option<plasma_protocol::InputIntent>,
    pub creating_since: Option<f64>,
    /// Client feedback above the status line. Informational notices expire.
    pub notice: Option<Notice>,
    pub notice_until: Option<f64>,
    /// The active session's pending retry, shown above the prompt and keyed
    /// by its assistant message when known.
    pub retry_notice: Option<(Option<String>, Notice, RetryClock)>,
    pub retry_feedback: Option<(String, Notice, f64)>,
    /// The newest message-page request per session. A response tagged with an
    /// older generation is stale and dropped.
    pub message_fetches: BTreeMap<String, u64>,
    pub message_positions: BTreeMap<String, u64>,
    pub older_fetches: BTreeMap<String, String>,
    pub history_holds: BTreeSet<String>,
    pub history_prepended: bool,
    /// The newest `session.active` request. A response tagged with an older
    /// generation is stale and dropped.
    pub active_fetch: u64,
    /// Per session, the newest `session.active` generation issued when a live
    /// execution event last set its running state. A snapshot requested no later
    /// than that event is older than it and leaves the session alone.
    pub status_events: BTreeMap<String, u64>,
    /// Inbox items waiting for consumption (user) or delivery (synthetic).
    pub queued: BTreeMap<String, QueuedItem>,
    pub input_receipts: BTreeMap<String, plasma_protocol::InputReceipt>,
    pub input_checks: BTreeMap<String, f64>,
    /// Request ID -> (session ID, lookup token, foreground).
    pub input_fetches: BTreeMap<String, (String, u64, bool)>,
    pub input_lookup_token: u64,
    /// Tokens through this value keep their slots but no longer own results.
    pub obsolete_input_lookup_through: u64,
    pub input_notice: Option<(String, String, Notice)>,
    pub saved_input_notice: Option<SavedInputNotice>,
    /// Saved-only submissions are GET candidates, never outbox entries.
    pub saved_input_checks: BTreeMap<String, String>,
    pub input_missing: BTreeSet<String>,
    /// The fullscreen transcript position for the active session.
    pub scroll: TranscriptScroll,
    /// The session whose retained range is held because the operator is
    /// scrolled away from its newest row: trimming the top would move the
    /// rows in view.
    pub scroll_hold: Option<String>,
    /// The settings stored in `state.toml`.
    pub settings: crate::settings::Settings,
    /// The screen the runtime draws on.
    pub screen: crate::config::ScreenMode,
    /// The live chord label per keybind id, set by the runtime from its
    /// keymap. An id missing here shows the manifest default; an empty label
    /// means the id is unbound.
    pub keybinds: BTreeMap<String, String>,
    /// The newest `/btw` question and its answer, `None` while it is asked.
    pub btw: Option<(String, Option<String>)>,
    pub pending_details: Option<String>,
    pub model_selection: Option<plasma_protocol::ModelSelection>,
    /// The rejected prompt to resend once a model is picked.
    pub model_retry: Option<String>,
    /// The stem the model list opened from `/stem` sets.
    pub stem_model: Option<String>,
    /// An OAuth attempt waiting for the code the provider showed;
    /// `/connect <integration> <code>` finishes it until it expires.
    pub oauth: Option<OAuthCode>,
    /// The `/mcp` and `/aclp` forms, the delete question and the import picks.
    pub manage: crate::manage::Manage,
    /// A stop of subagents that waits for the next key: `y` confirms.
    pub stop_ask: Option<StopAsk>,
}

/// The subagents a stop was asked for, by task id, and what the question named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopAsk {
    pub tasks: Vec<String>,
    pub label: String,
}

/// A background task that finished well; a failure, timeout or cancel stays
/// in view because someone may need to act on it.
fn is_quiet_note(block: &Block) -> bool {
    matches!(
        block.kind,
        crate::transcript::BlockKind::TaskNote {
            status: plasma_protocol::TaskStatus::Completed,
            ..
        }
    )
}

/// An OAuth attempt that completes with a pasted code.
#[derive(Debug, Clone, PartialEq)]
pub struct OAuthCode {
    pub integration: String,
    pub attempt: String,
    /// Epoch milliseconds after which the server no longer accepts the code.
    pub expires: f64,
}

/// When a retry's backoff ends, and the rest of its notice after the clock.
#[derive(Debug, Clone, PartialEq)]
pub struct RetryClock {
    pub deadline: Option<f64>,
    pub tail: String,
}

impl RetryClock {
    pub fn text(&self, now: f64) -> String {
        match self.deadline.map(|deadline| deadline - now) {
            Some(left) if left > 0.0 => {
                format!("retrying in {}s{}", (left / 1000.0).ceil(), self.tail)
            }
            _ => format!("retrying{}", self.tail),
        }
    }
}

/// A one-line notice and whether it reports a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl Notice {
    pub fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: true,
        }
    }
}

/// One enqueued user or synthetic inbox item awaiting delivery.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedItem {
    pub created: f64,
    pub files: Vec<String>,
    pub session_id: String,
    pub synthetic: bool,
    pub text: String,
    pub description: Option<String>,
    pub source: Option<String>,
    pub status: Option<plasma_protocol::TaskStatus>,
}

pub const CHECKING_SAVED_INPUTS: &str =
    "Checking saved submissions; use /recover-draft to recover a rejected draft";
pub const CHECKING_INPUT_RECOVERY: &str =
    "Checking submission status; unknown submissions aren't restored";

#[derive(Debug, Clone)]
pub struct SavedInputNotice {
    pub(crate) session_id: String,
    pub(crate) input_ids: Vec<String>,
    notice: Notice,
    pub(crate) until: Option<f64>,
}

impl AppState {
    pub fn set_saved_input_notice(
        &mut self,
        session_id: &str,
        mut input_ids: Vec<String>,
        text: &'static str,
    ) {
        input_ids.retain(|id| {
            self.saved_input_checks
                .get(id)
                .is_some_and(|owner| owner == session_id)
        });
        self.saved_input_notice = (!input_ids.is_empty()).then(|| SavedInputNotice {
            session_id: session_id.to_owned(),
            input_ids,
            notice: Notice::info(text),
            until: None,
        });
    }

    pub fn displayed_notice(&self) -> Option<&Notice> {
        self.notice
            .as_ref()
            .or_else(|| {
                self.saved_input_notice
                    .as_ref()
                    .map(|checking| &checking.notice)
            })
            .or_else(|| self.input_notice.as_ref().map(|(_, _, notice)| notice))
    }

    pub fn owns_input_lookup(&self, session: &str, id: &str, token: u64) -> bool {
        token > self.obsolete_input_lookup_through && self.reserves_input_lookup(session, id, token)
    }

    pub(crate) fn reserves_input_lookup(&self, session: &str, id: &str, token: u64) -> bool {
        self.input_fetches
            .get(id)
            .is_some_and(|(owner, current, _)| owner == session && *current == token)
    }

    pub(crate) fn set_notice(&mut self, notice: Notice) {
        self.notice_until = None;
        self.notice = Some(notice);
    }

    pub fn active_session(&self) -> Option<&str> {
        self.active_session.as_deref()
    }

    pub(crate) fn resumed_parent(&self, session_id: &str) -> Option<&str> {
        let hint = self
            .sessions
            .get(session_id)
            .and_then(|summary| summary.resumed_parent_id.as_deref());
        self.workflow.resumed_parent(session_id, hint)
    }

    pub(crate) fn task_parent(&self, session_id: &str) -> Option<&str> {
        self.resumed_parent(session_id)
            .or_else(|| self.sessions.get(session_id)?.parent_id.as_deref())
            .or_else(|| {
                self.workflow.tasks().find_map(|task| {
                    (task.session_id.as_deref() == Some(session_id)
                        && task.kind.as_deref() != Some("resumed"))
                    .then_some(task.parent_id.as_str())
                })
            })
    }

    pub fn retry_notice(&self) -> Option<&Notice> {
        let active = self.active_session()?;
        self.retry_feedback
            .as_ref()
            .filter(|(session, _, until)| session == active && self.connection.now() < *until)
            .map(|(_, notice, _)| notice)
            .or_else(|| self.retry_notice.as_ref().map(|(_, notice, _)| notice))
    }

    pub(crate) fn clear_retry(&mut self, session: &str) {
        if self.active_session() == Some(session) {
            self.retry_notice = None;
        }
        if self
            .retry_feedback
            .as_ref()
            .is_some_and(|(id, _, _)| id == session)
        {
            self.retry_feedback = None;
        }
    }

    /// The sessions whose requests the active view answers: the active session
    /// first, then every descendant known from a session read or a task.
    /// Empty without an active session.
    pub fn request_scope(&self) -> Vec<String> {
        let Some(active) = self.active_session.clone() else {
            return Vec::new();
        };
        let edges: Vec<(&str, &str)> = self
            .sessions
            .summaries()
            .into_iter()
            .filter_map(|summary| {
                summary
                    .parent_id
                    .as_deref()
                    .map(|parent| (parent, summary.id.as_str()))
            })
            .chain(self.sessions.summaries().into_iter().filter_map(|summary| {
                let hint = summary.resumed_parent_id.as_deref()?;
                self.workflow
                    .resumed_parent(&summary.id, Some(hint))
                    .map(|parent| (parent, summary.id.as_str()))
            }))
            .chain(
                self.workflow
                    .tasks()
                    .filter(|task| {
                        task.kind.as_deref() != Some("resumed") || is_resumed_attachment(task)
                    })
                    .filter_map(|task| {
                        task.session_id
                            .as_deref()
                            .map(|child| (task.parent_id.as_str(), child))
                    }),
            )
            .collect();
        let mut scope = vec![active];
        let mut index = 0;
        while index < scope.len() {
            let parent = scope[index].clone();
            for (_, child) in edges.iter().filter(|(from, _)| *from == parent) {
                if !scope.iter().any(|known| known == child) {
                    scope.push((*child).to_string());
                }
            }
            index += 1;
        }
        scope
    }

    /// The sessions that keep a transcript: the request scope, whose children
    /// show their newest activity from theirs, then the active session's
    /// ancestors.
    pub fn transcript_scope(&self) -> Vec<String> {
        let mut scope = self.request_scope();
        let mut current = self.active_session();
        while let Some(session_id) = current {
            let parent = self
                .task_parent(session_id)
                .filter(|parent| !scope.iter().any(|id| id.as_str() == *parent));
            if let Some(parent) = parent {
                scope.push(parent.to_owned());
            }
            current = parent;
        }
        scope
    }

    /// Blocks for the active session with the current reasoning preference.
    pub fn blocks(&self) -> Vec<std::sync::Arc<Block>> {
        let mut blocks = self.shaped();
        if self.quiet {
            blocks.retain(|block| !is_quiet_note(block));
        }
        blocks
    }

    /// [`Self::blocks`] before quiet mode drops its notes.
    pub fn shaped(&self) -> Vec<std::sync::Arc<Block>> {
        let Some(session_id) = self.active_session() else {
            return Vec::new();
        };
        let visible = self.overlays.reasoning_visible(session_id);
        // Inline mode has already written earlier rows to scrollback, so
        // only fullscreen can fold later calls into them.
        if self.settings.compact_tools() && self.screen == crate::config::ScreenMode::Fullscreen {
            self.transcript
                .shaped_blocks(session_id, visible, Shape::Grouped)
        } else if self.screen == crate::config::ScreenMode::Inline
            && self.awaiting_input(session_id)
        {
            self.transcript
                .shaped_blocks(session_id, visible, Shape::Held)
        } else {
            self.transcript.blocks(session_id, visible)
        }
    }

    /// How many notes quiet mode hides in the active session, `None` while it
    /// is off.
    pub fn quiet_hidden(&self) -> Option<usize> {
        if !self.quiet {
            return None;
        }
        let session_id = self.active_session()?;
        let visible = self.overlays.reasoning_visible(session_id);
        Some(
            self.transcript
                .blocks(session_id, visible)
                .iter()
                .filter(|block| is_quiet_note(block))
                .count(),
        )
    }

    /// Accepted inputs stay here until a receipt names the consuming step.
    pub fn prompt_suggestion(&self) -> Option<&str> {
        let (_, revision) = self.suggestion_turn.as_ref()?;
        let sid = self.active_session()?;
        let text = self.suggestion.as_deref()?;
        if *revision != self.composer.revision()
            || self.sessions.is_running(sid)
            || !self.composer.draft().is_empty()
            || self.composer.mode() != crate::composer::Mode::Prompt
            || !self.overlays.is_empty()
            || self.queued.values().any(|entry| entry.session_id == sid)
            || self.composer.pending().any(|entry| entry.session_id == sid)
        {
            return None;
        }
        let scope = self.request_scope();
        (self.requests.permission_in(&scope).is_none() && self.requests.form_in(&scope).is_none())
            .then_some(text)
    }

    pub(crate) fn clear_suggestion(&mut self) {
        self.suggestion_turn = None;
        self.suggestion = None;
    }

    /// Local feedback before the server reports an executing turn. It does not
    /// make the session interruptible or change how prompts are delivered.
    pub fn starting_turn(&self) -> Option<f64> {
        if !self.connection.is_connected() {
            return None;
        }
        let Some(session_id) = self.active_session() else {
            return self.creating_since;
        };
        if self.sessions.is_running(session_id) {
            return None;
        }
        self.composer
            .pending()
            .find(|entry| {
                entry.direct
                    && entry.session_id == session_id
                    && self
                        .input_receipts
                        .get(&entry.prompt_id)
                        .is_none_or(|receipt| {
                            receipt.state == plasma_protocol::InputState::Admitted
                                && receipt.admission
                                    == Some(plasma_protocol::InputAdmission::Started)
                        })
            })
            .map(|entry| entry.created)
    }

    pub fn pending_prompts(&self) -> Vec<crate::prompt::PendingPrompt> {
        use crate::prompt::{PendingPrompt, PromptSubmission, phase};
        let Some(session_id) = self.active_session() else {
            return Vec::new();
        };
        let mut entries: Vec<_> = self
            .composer
            .pending()
            .filter(|entry| entry.session_id == session_id)
            .collect();
        entries.sort_by_key(|entry| entry.generation);
        let shown: Vec<_> = entries
            .iter()
            .filter(|entry| entry.direct)
            .map(|entry| entry.prompt_id.clone())
            .collect();
        entries.retain(|entry| !entry.direct);
        let mut pending: Vec<_> = entries
            .iter()
            .map(|entry| {
                let receipt = self.input_receipts.get(&entry.prompt_id);
                let intent = receipt.map_or(entry.intent, crate::prompt::intent);
                let phase = phase(receipt, intent, entry.submission);
                let created = self
                    .queued
                    .get(&entry.prompt_id)
                    .map_or(entry.created, |item| item.created);
                (
                    created,
                    PendingPrompt {
                        text: entry.text.clone(),
                        label: phase.label().to_string(),
                        phase,
                        attachments: entry.files.len(),
                        intent,
                    },
                )
            })
            .collect();
        for (id, item) in &self.queued {
            if item.session_id != session_id
                || item.synthetic
                || shown.contains(id)
                || entries.iter().any(|entry| entry.prompt_id == *id)
            {
                continue;
            }
            let receipt = self.input_receipts.get(id);
            let intent = receipt.map_or(plasma_protocol::InputIntent::Queue, crate::prompt::intent);
            let phase = phase(receipt, intent, PromptSubmission::Checking);
            pending.push((
                item.created,
                PendingPrompt {
                    text: item.text.clone(),
                    label: phase.label().to_string(),
                    phase,
                    attachments: item.files.len(),
                    intent,
                },
            ));
        }
        pending.sort_by(|(left, _), (right, _)| left.total_cmp(right));
        pending.into_iter().map(|(_, prompt)| prompt).collect()
    }

    fn awaiting_input(&self, session_id: &str) -> bool {
        self.composer
            .pending()
            .any(|entry| entry.session_id == session_id)
            || self
                .queued
                .values()
                .any(|item| item.session_id == session_id && !item.synthetic)
    }

    /// The startup/session-switch page for the active session.
    pub fn emission(&self) -> Option<Emission> {
        let session_id = self.active_session()?;
        if self.awaiting_input(session_id) {
            return None;
        }
        let visible = self.overlays.reasoning_visible(session_id);
        Some(self.transcript.emit_recent(session_id, visible))
    }

    /// Milliseconds from `started` to the client clock. The value stops moving
    /// while disconnected because ticks are ignored.
    pub fn elapsed_ms(&self, started: f64) -> f64 {
        self.connection.now() - started
    }
}
