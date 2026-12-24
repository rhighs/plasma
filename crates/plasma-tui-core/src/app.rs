use crate::composer::Composer;
use crate::config::Config;
use crate::overlay::Overlays;
use crate::scroll::TranscriptScroll;
use crate::session::Sessions;
use crate::tasks::TaskState;
use crate::transcript::{Block, Emission, MessageKind, Shape, Transcript};
use plasma_protocol::{
    AgentInfo, CommandInfo, FileEntry, FormAnswer, FormField, FormInfo, FormOption, FormValue,
    IntegrationInfo, LocationInfo, McpServer, ModelInfo, SkillInfo,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

const SEEN_EVENT_LIMIT: usize = 4096;

const SESSION_TRACKING_LIMIT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionStatus {
    Disconnected,
    Connected,
}

#[derive(Debug, Clone)]
pub struct Connection {
    status: ConnectionStatus,
    now: f64,
    seen: SeenEvents,
    resync_pending: bool,
    invalid_known_payload: bool,
    resynced_at: Option<f64>,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            status: ConnectionStatus::Disconnected,
            now: 0.0,
            seen: SeenEvents::default(),
            resync_pending: false,
            invalid_known_payload: false,
            resynced_at: None,
        }
    }
}

impl Connection {
    pub fn status(&self) -> ConnectionStatus {
        self.status
    }

    pub fn now(&self) -> f64 {
        self.now
    }

    pub fn is_connected(&self) -> bool {
        self.status == ConnectionStatus::Connected
    }

    pub(crate) fn tick(&mut self, now: f64) {
        if self.status == ConnectionStatus::Connected {
            self.now = now;
        }
    }

    pub(crate) fn connect(&mut self) -> bool {
        let was_connected = self.status == ConnectionStatus::Connected;
        self.status = ConnectionStatus::Connected;
        if !was_connected {
            self.resync_pending = false;
            self.invalid_known_payload = false;
            self.seen.forget_live();
        }
        !was_connected
    }

    pub(crate) fn shutdown(&mut self) {
        self.status = ConnectionStatus::Disconnected;
    }

    pub(crate) fn record_event(&mut self, event_id: &str, durable: bool) -> bool {
        self.seen.insert(event_id, durable)
    }

    pub(crate) fn lose_event(&mut self) {
        self.resync_pending = true;
    }

    pub fn invalid_known_payload(&self) -> bool {
        self.invalid_known_payload
    }

    pub(crate) fn lose_invalid_known_payload(&mut self) {
        self.lose_event();
        self.invalid_known_payload |= self.is_connected();
    }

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
        true
    }
}

const RESYNC_INTERVAL_MS: f64 = 1000.0;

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

#[derive(Debug, Clone, Default)]
pub struct LocationState {
    pub info: Option<LocationInfo>,
    pub config: Config,
    pub branch: Option<String>,
    pub synced: Option<String>,
}

impl LocationState {
    pub fn directory(&self) -> Option<&str> {
        self.info.as_ref().map(|info| info.directory.as_str())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormInput {
    pending: bool,
    values: BTreeMap<String, String>,
    picks: BTreeMap<String, Vec<String>>,
    focus: usize,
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
            pending: false,
            focus: 0,
            option: 0,
            error: None,
        };
        input.option = visible_fields(form)
            .first()
            .map_or(0, |field| input.selected_option(field));
        input
    }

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

    pub fn picks(&self, key: &str) -> &[String] {
        self.picks.get(key).map_or(&[], Vec::as_slice)
    }

    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn focus(&self) -> usize {
        self.focus
    }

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

#[derive(Debug, Clone, Default)]
pub struct Requests {
    generation: u64,
    pub(crate) pending_forms: BTreeMap<String, u64>,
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

    pub fn forms(&self) -> &[FormInfo] {
        &self.forms
    }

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
        self.forms
            .iter()
            .filter(|form| form.session_id == session_id && !is_posted(form))
            .count()
    }

    pub fn sessions(&self) -> BTreeSet<&str> {
        self.forms
            .iter()
            .map(|form| form.session_id.as_str())
            .collect()
    }

    pub fn scroll(&self) -> usize {
        self.scroll
    }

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

    pub fn queue_form(&mut self, form: FormInfo) {
        self.generation = self.generation.wrapping_add(1);
        if self.forms.iter().any(|queued| queued.id == form.id) {
            return;
        }
        self.insert_new(form);
    }

    fn insert_new(&mut self, form: FormInfo) {
        self.inputs
            .entry(form.id.clone())
            .or_insert_with(|| FormInput::for_form(&form));
        self.forms.push(form);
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

    pub(crate) fn begin_form(&mut self, form_id: &str) -> Option<String> {
        let form = self.forms.iter().find(|f| f.id == form_id)?;
        let input = self.inputs.get_mut(form_id)?;
        if input.pending {
            return None;
        }
        input.pending = true;
        input.error = None;
        Some(form.session_id.clone())
    }

    pub(crate) fn fail_form(&mut self, form_id: &str, message: String) {
        self.invalidate_reads();
        if let Some(input) = self.inputs.get_mut(form_id) {
            input.pending = false;
            input.set_error(Some(message));
        }
    }

    pub fn form_input_mut(&mut self, form_id: &str) -> Option<&mut FormInput> {
        self.inputs.get_mut(form_id).filter(|input| !input.pending)
    }

    pub fn focus_form(&mut self, form_id: &str, delta: isize) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let count = fields.len();
        let Some(input) = self.inputs.get_mut(form_id).filter(|input| !input.pending) else {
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

    pub fn move_form_option(&mut self, form_id: &str, delta: isize) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(input) = self.inputs.get_mut(form_id).filter(|input| !input.pending) else {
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

    pub fn pick_form_option(&mut self, form_id: &str) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(input) = self.inputs.get_mut(form_id).filter(|input| !input.pending) else {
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

    pub fn form_at_last(&self, form_id: &str) -> bool {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return true;
        };
        let focus = self.inputs.get(form_id).map_or(0, FormInput::focus);
        focus + 1 >= visible_fields(form).len()
    }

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
        if let Some(input) = self.inputs.get_mut(form_id).filter(|input| !input.pending)
            && let Some(buffer) = input.values.get_mut(&key)
        {
            if single && input.option < picked.len() && picked.contains(buffer) {
                buffer.clear();
            }
            buffer.push(value);
            if single && !picked.is_empty() {
                input.option = picked.len();
            }
            input.error = None;
        }
    }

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
        if let FormField::String {
            options,
            custom: Some(false),
            ..
        } = field
            && !options.is_empty()
        {
            return;
        }
        let key = field.key().to_string();
        if let Some(input) = self.inputs.get_mut(form_id).filter(|input| !input.pending) {
            if let FormField::String { options, .. } = field
                && !options.is_empty()
                && !typing_custom(input, field)
            {
                return;
            }
            if let Some(buffer) = input.values.get_mut(&key) {
                if let Some((idx, _)) = unicode_segmentation::UnicodeSegmentation::grapheme_indices(
                    buffer.as_str(),
                    true,
                )
                .next_back()
                {
                    buffer.truncate(idx);
                }
                input.error = None;
            }
        }
    }

    pub fn toggle_form(&mut self, form_id: &str) {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return;
        };
        let fields = visible_fields(form);
        let Some(field) = fields.get(self.inputs.get(form_id).map_or(0, FormInput::focus)) else {
            return;
        };
        let key = field.key().to_string();
        let Some(input) = self.inputs.get_mut(form_id).filter(|input| !input.pending) else {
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

    pub fn choose_form(&mut self, form_id: &str, number: usize) -> bool {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return false;
        };
        let fields = visible_fields(form);
        let Some(input) = self.inputs.get_mut(form_id).filter(|input| !input.pending) else {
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

    pub fn form_choices(&self, form_id: &str) -> usize {
        let Some(form) = self.forms.iter().find(|form| form.id == form_id) else {
            return 0;
        };
        let focus = self.inputs.get(form_id).map_or(0, FormInput::focus);
        visible_fields(form)
            .get(focus)
            .map_or(0, |field| field_choices(field).len())
    }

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
                            .ok()
                            .filter(|n| n.is_finite())
                            .ok_or_else(|| format!("{} must be a number", field_label(field)))?;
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

    pub fn replace_forms(&mut self, session_id: &str, forms: Vec<FormInfo>) {
        self.replace_matching(forms, |form| form.session_id == session_id);
    }

    pub(crate) fn defer_question(&mut self, id: &str) {
        self.invalidate_reads();
        if let Some(form) = self
            .forms
            .iter_mut()
            .find(|form| form.id == id && is_question(form))
            && let Some(meta) = form.metadata.as_mut()
        {
            meta.insert("blocking".into(), false.into());
        }
    }

    pub fn replace_questions(&mut self, questions: Vec<FormInfo>) {
        self.replace_matching(questions, is_question);
    }

    fn replace_matching(&mut self, forms: Vec<FormInfo>, matches: impl Fn(&FormInfo) -> bool) {
        self.forms.retain(|queued| {
            if !matches(queued) || self.inputs.get(&queued.id).is_some_and(FormInput::pending) {
                return true;
            }
            if !forms.iter().any(|form| form.id == queued.id) {
                self.inputs.remove(&queued.id);
                if self.open.as_ref() == Some(&queued.id) {
                    self.open = None;
                }
            }
            false
        });
        for form in forms {
            if let Some(queued) = self.forms.iter_mut().find(|queued| queued.id == form.id) {
                *queued = form;
            } else {
                self.insert_new(form);
            }
        }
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

pub fn typable(field: &FormField) -> bool {
    matches!(field, FormField::String { options, custom, .. } if !options.is_empty() && *custom != Some(false))
}

pub fn visible_fields(form: &FormInfo) -> Vec<&FormField> {
    form.fields
        .iter()
        .filter(|field| !field_hidden(field))
        .collect()
}

pub fn field_options(field: &FormField) -> &[FormOption] {
    match field {
        FormField::String { options, .. } | FormField::Multiselect { options, .. } => options,
        _ => &[],
    }
}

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
    pub fn begin(&mut self) {
        self.loading = true;
        self.error = None;
    }

    pub fn succeed(&mut self, items: Vec<T>) {
        self.items = items;
        self.loaded = true;
        self.loading = false;
        self.error = None;
    }

    pub fn fail(&mut self, error: String) {
        self.loading = false;
        self.error = Some(error);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogPart {
    Sessions,
    Models,
    Agents,
    Commands,
    Skills,
    Mcp,
    Integrations,
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub models: Loaded<ModelInfo>,
    pub agents: Loaded<AgentInfo>,
    pub commands: Loaded<CommandInfo>,
    pub skills: Loaded<SkillInfo>,
    pub mcp: Loaded<McpServer>,
    pub integrations: Loaded<IntegrationInfo>,
    pub files: FileMatches,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileMatches {
    pub requested: Option<String>,
    pub query: String,
    pub directory: Option<String>,
    pub entries: Vec<FileEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct AppState {
    pub connection: Connection,
    pub location: LocationState,
    pub sessions: Sessions,
    pub active_session: Option<String>,
    pub home_on: bool,
    pub home_sel: Option<crate::home::Selected>,
    pub home_return: Option<String>,
    pub home_return_rev: Option<u64>,
    pub activity: std::collections::HashMap<String, String>,
    pub todos: std::collections::HashMap<String, Vec<crate::todo::TodoItem>>,
    pub transcript: Transcript,
    pub composer: Composer,
    pub catalog: Catalog,
    pub skill_settings: Option<plasma_protocol::SkillSettings>,
    pub overlays: Overlays,
    pub requests: Requests,
    pub tasks: TaskState,
    pub creating: Option<Creating>,
    pub notice: Option<Notice>,
    pub notice_until: Option<f64>,
    pub retry_notice: Option<(Option<String>, Notice, RetryClock)>,
    pub retry_feedback: Option<(String, Notice, f64)>,
    pub retry_statuses: HashMap<String, RetryStatus>,
    pub retry_notices: HashMap<String, (Option<String>, Notice, RetryClock)>,
    pub last_progress: HashMap<String, f64>,
    pub turns: HashMap<String, Turn>,
    pub message_fetches: BTreeMap<String, u64>,
    pub message_positions: BTreeMap<String, u64>,
    pub older_fetches: BTreeMap<String, String>,
    pub history_holds: BTreeSet<String>,
    pub history_prepended: bool,
    pub active_fetch: u64,
    pub status_events: BTreeMap<String, u64>,
    pub queued: BTreeMap<String, QueuedItem>,
    pub input_receipts: BTreeMap<String, plasma_protocol::InputReceipt>,
    pub terminal_receipts: VecDeque<String>,
    pub scroll: TranscriptScroll,
    pub scroll_hold: Option<String>,
    pub settings: crate::settings::Settings,
    pub settings_custom: crate::settings::SettingsCustom,
    pub settings_pending: crate::settings::PendingSettings,
    pub configured_subagent_rows: Option<crate::settings::SubagentRows>,
    pub configured_thinking: Option<bool>,
    pub configured_motion: Option<bool>,
    pub screen: crate::config::ScreenMode,
    pub keybinds: BTreeMap<String, String>,
    pub model_selection: Option<plasma_protocol::ModelSelection>,
    pub model_retry: Option<String>,
    pub manage: crate::manage::Manage,
    pub stop_ask: Option<StopAsk>,
    pub system_stats: Option<(String, crate::footer::SystemStats, f64)>,
    pub resource_status: Option<plasma_protocol::ResourceStatus>,
    pub resources_live_seen: bool,
    pub sandbox: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Creating {
    pub intent: plasma_protocol::InputIntent,
    pub since: f64,
    pub draft: crate::composer::Snapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopAsk {
    pub tasks: Vec<String>,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub started: f64,
    pub calls: HashSet<(String, String)>,
    pub end: Option<TurnEnd>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnEnd {
    pub at: f64,
    pub succeeded: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RetryStatus {
    pub attempt: Option<u32>,
    pub of: Option<u32>,
    pub next_at: Option<f64>,
    pub message_id: Option<String>,
}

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

impl AppState {
    pub fn subagent_rows(&self) -> Option<usize> {
        use crate::settings::SubagentRows;
        match self
            .settings
            .subagent_rows
            .or(self.configured_subagent_rows)
        {
            Some(SubagentRows::Fit) => None,
            Some(SubagentRows::Limit(rows)) => Some(rows.get() as usize),
            None => Some(10),
        }
    }

    pub fn motion(&self) -> bool {
        self.settings
            .motion
            .or(self.configured_motion)
            .unwrap_or(true)
    }

    pub fn displayed_notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub(crate) fn set_notice(&mut self, notice: Notice) {
        self.notice_until = None;
        self.notice = Some(notice);
    }

    pub fn active_session(&self) -> Option<&str> {
        self.active_session.as_deref()
    }

    pub fn task_parent(&self, session_id: &str) -> Option<&str> {
        self.sessions
            .get(session_id)
            .and_then(|summary| summary.parent_id.as_deref())
            .or_else(|| {
                self.tasks.tasks().find_map(|task| {
                    (task.session_id.as_deref() == Some(session_id))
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

    pub fn retry_status(&self, session_id: &str) -> Option<&RetryStatus> {
        self.retry_statuses.get(session_id)
    }

    pub fn last_progress(&self, session_id: &str) -> Option<f64> {
        self.last_progress.get(session_id).copied()
    }

    pub fn turn_since(&self, session_id: &str) -> Option<f64> {
        self.turns
            .get(session_id)
            .filter(|turn| turn.end.is_none())
            .map(|turn| turn.started)
            .or_else(|| {
                let messages = self.transcript.messages(session_id);
                messages
                    .iter()
                    .rev()
                    .find(|message| matches!(message.kind, MessageKind::User { .. }))
                    .or_else(|| messages.last())
                    .map(|message| message.created)
            })
    }

    pub fn finished_turn(&self) -> Option<(&Turn, TurnEnd)> {
        let session_id = self.active_session()?;
        let prompted = self
            .composer
            .pending()
            .any(|entry| entry.direct && entry.session_id == session_id);
        if prompted || self.sessions.is_running(session_id) {
            return None;
        }
        let turn = self.turns.get(session_id)?;
        Some((turn, turn.end?))
    }

    pub(crate) fn start_turn(&mut self, session_id: &str, at: f64) {
        let prompted = self
            .composer
            .pending()
            .find(|entry| {
                entry.direct
                    && entry.session_id == session_id
                    && self
                        .input_receipts
                        .get(&entry.prompt_id)
                        .is_some_and(|receipt| {
                            receipt.state == plasma_protocol::InputState::Delivered
                        })
            })
            .map(|entry| entry.created);
        self.turns.insert(
            session_id.to_string(),
            Turn {
                started: prompted.unwrap_or(at),
                calls: HashSet::new(),
                end: None,
            },
        );
    }

    pub(crate) fn set_retry_status(&mut self, session_id: &str, status: RetryStatus) {
        if !self.retry_statuses.contains_key(session_id)
            && self.retry_statuses.len() >= SESSION_TRACKING_LIMIT
            && let Some(evict) = self
                .retry_statuses
                .keys()
                .find(|id| !self.sessions.is_running(id))
                .or_else(|| self.retry_statuses.keys().next())
                .cloned()
        {
            self.retry_statuses.remove(&evict);
            self.retry_notices.remove(&evict);
        }
        self.retry_statuses.insert(session_id.to_string(), status);
    }

    pub(crate) fn set_retry_notice(
        &mut self,
        session_id: &str,
        entry: (Option<String>, Notice, RetryClock),
    ) {
        if self.active_session() == Some(session_id) {
            self.retry_notice = Some(entry.clone());
        }
        self.retry_notices.insert(session_id.to_string(), entry);
    }

    pub(crate) fn restore_retry_notice(&mut self, session_id: &str) {
        let now = self.connection.now();
        self.retry_notice =
            self.retry_notices
                .get(session_id)
                .cloned()
                .map(|(mid, mut notice, clock)| {
                    notice.text = clock.text(now);
                    (mid, notice, clock)
                });
    }

    pub(crate) fn clear_retry_status(&mut self, session_id: &str, message_id: Option<&str>) {
        let should_clear = self.retry_statuses.get(session_id).is_some_and(|status| {
            message_id.is_none()
                || status.message_id.is_none()
                || status.message_id.as_deref() == message_id
        });
        if should_clear {
            self.retry_statuses.remove(session_id);
            self.retry_notices.remove(session_id);
            self.sessions.set_retrying(session_id, false);
        } else if self
            .retry_notices
            .get(session_id)
            .is_some_and(|(retry_id, _, _)| {
                message_id.is_none() || retry_id.is_none() || retry_id.as_deref() == message_id
            })
        {
            self.retry_notices.remove(session_id);
        }
    }

    pub(crate) fn record_progress(&mut self, session_id: &str, at: f64) {
        let at = if at.is_finite() && at > 0.0 {
            at
        } else {
            self.connection.now()
        };
        if !at.is_finite() || at <= 0.0 {
            return;
        }
        if let Some(prev) = self.last_progress.get_mut(session_id) {
            if at > *prev {
                *prev = at;
            }
            return;
        }
        if self.last_progress.len() >= SESSION_TRACKING_LIMIT
            && let Some(oldest) = self
                .last_progress
                .iter()
                .min_by(|a, b| a.1.total_cmp(b.1))
                .map(|(k, _)| k.clone())
        {
            self.last_progress.remove(&oldest);
        }
        self.last_progress.insert(session_id.to_string(), at);
    }

    pub(crate) fn clear_progress(&mut self, session_id: &str) {
        self.last_progress.remove(session_id);
        if self
            .turns
            .get(session_id)
            .is_some_and(|turn| turn.end.is_none())
        {
            self.turns.remove(session_id);
        }
        self.activity.remove(session_id);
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
        self.retry_statuses.remove(session);
        self.retry_notices.remove(session);
        self.sessions.set_retrying(session, false);
    }

    pub fn request_scope(&self) -> Vec<String> {
        let Some(active) = self.active_session.as_deref() else {
            return Vec::new();
        };
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for summary in self.sessions.iter() {
            if let Some(parent) = summary.parent_id.as_deref() {
                children
                    .entry(parent)
                    .or_default()
                    .push(summary.id.as_str());
            }
        }
        for task in self.tasks.tasks() {
            if let Some(child) = task.session_id.as_deref() {
                children
                    .entry(task.parent_id.as_str())
                    .or_default()
                    .push(child);
            }
        }
        let mut order: Vec<&str> = vec![active];
        let mut visited: HashSet<&str> = HashSet::from([active]);
        let mut index = 0;
        while index < order.len() {
            let parent = order[index];
            if let Some(kids) = children.get(parent) {
                for &child in kids {
                    if visited.insert(child) {
                        order.push(child);
                    }
                }
            }
            index += 1;
        }
        order.into_iter().map(str::to_owned).collect()
    }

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

    pub fn blocks(&self) -> Vec<std::sync::Arc<Block>> {
        let Some(session_id) = self.active_session() else {
            return Vec::new();
        };
        let visible = self.overlays.reasoning_visible(session_id);
        let held =
            self.screen == crate::config::ScreenMode::Inline && self.awaiting_input(session_id);
        match (self.settings.compact_tools(), held) {
            (true, true) => self
                .transcript
                .shaped_blocks(session_id, visible, Shape::GroupedHeld),
            (true, false) => self
                .transcript
                .shaped_blocks(session_id, visible, Shape::Grouped),
            (false, true) => self
                .transcript
                .shaped_blocks(session_id, visible, Shape::Held),
            (false, false) => self.transcript.blocks(session_id, visible),
        }
    }

    pub fn starting_turn(&self) -> Option<f64> {
        if !self.connection.is_connected() {
            return None;
        }
        let Some(session_id) = self.active_session() else {
            return self.creating.as_ref().map(|creating| creating.since);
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
            let phase = phase(receipt, intent, PromptSubmission::Accepted);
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

    pub fn can_emit(&self) -> bool {
        self.active_session()
            .is_some_and(|session_id| !self.awaiting_input(session_id))
    }

    pub fn emission(&self) -> Option<Emission> {
        let session_id = self.active_session()?;
        if self.awaiting_input(session_id) {
            return None;
        }
        let visible = self.overlays.reasoning_visible(session_id);
        Some(self.transcript.emit_recent(session_id, visible))
    }

    pub fn elapsed_ms(&self, started: f64) -> f64 {
        self.connection.now() - started
    }

    pub fn reasoning_default(&self) -> bool {
        self.settings
            .thinking
            .or(self.configured_thinking)
            .unwrap_or(true)
    }

    pub fn effective_skills(&self) -> Option<plasma_protocol::SkillSettings> {
        let saved = self.skill_settings?;
        let pending = &self.settings_pending.skills.val;
        Some(plasma_protocol::SkillSettings {
            enabled: pending.enabled.unwrap_or(saved.enabled),
            model: pending.model.unwrap_or(saved.model),
        })
    }

    pub fn effective_compact_at(&self) -> Option<u8> {
        self.settings_pending
            .compact_at
            .val
            .or(self.location.config.compaction.and_then(|c| c.at))
    }

    pub fn effective_resources(&self) -> plasma_protocol::ResourceSettings {
        let mut res = self.saved_resources();
        let pending = &self.settings_pending.resources.val;
        res.enabled = pending.enabled.unwrap_or(res.enabled);
        if let Some(memory) = &pending.memory {
            res.memory.clone_from(memory);
        }
        if let Some(cpu) = &pending.cpu {
            res.cpu.clone_from(cpu);
        }
        res
    }

    fn saved_resources(&self) -> plasma_protocol::ResourceSettings {
        if let Some(res) = self.location.config.resources.clone() {
            return res;
        }
        if self.sandbox.is_some() {
            return plasma_protocol::ResourceSettings {
                enabled: self.resource_status.as_ref().is_none_or(|s| s.enabled),
                environment: "sandbox".to_owned(),
                memory: "50%".to_owned(),
                cpu: "50%".to_owned(),
                max_processes: None,
                persisted: false,
                status: self.resource_status.clone(),
            };
        }
        plasma_protocol::ResourceSettings {
            persisted: true,
            ..plasma_protocol::ResourceSettings::default()
        }
    }
}
