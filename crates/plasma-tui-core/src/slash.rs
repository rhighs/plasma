//! Slash commands from the manifest, answered by the client.
//!
//! Only a draft that starts with `/` reaches this module: `new` typed as a
//! word is a prompt. A manifest name runs here; a name only the
//! server lists runs on the server. A discovered workflow asks for approval;
//! anything else stays a prompt.

use crate::app::{AppState, Notice};
use crate::commands::{self, CommandSpec, Scope};
use crate::composer::{is_known_command, is_known_skill, slash_command};
use crate::config::ScreenMode;
use crate::goal::{self, GoalCommand};
use crate::msg::{Effect, ExportFormat};
use crate::overlay::Overlay;
use crate::settings::THEMES;
use crate::transcript::{MessageKind, task_notification};
use crate::update::{push_overlay, set_theme, switch_model};

enum CommandTarget {
    Login,
    Builtin(&'static CommandSpec),
    Server,
    Workflow,
}

fn command_target(state: &AppState, name: &str) -> Option<CommandTarget> {
    if name == "login" {
        Some(CommandTarget::Login)
    } else if let Some(spec) = commands::find(name) {
        Some(CommandTarget::Builtin(spec))
    } else if is_known_command(&state.catalog.commands.items, name)
        || is_known_skill(&state.catalog.skills.items, name)
    {
        Some(CommandTarget::Server)
    } else if !state.stem_run()
        && state
            .active_session()
            .is_some_and(|sid| state.workflow.definition(sid, name).is_some())
    {
        Some(CommandTarget::Workflow)
    } else {
        None
    }
}

/// Whether submission handles the current draft as a slash command.
pub fn draft_is_command(state: &AppState) -> bool {
    if state.composer.mode() != crate::composer::Mode::Prompt {
        return false;
    }
    let draft = state.composer.draft();
    // A folded paste in the arguments cannot change the leading command name.
    let head = draft.split_whitespace().next().unwrap_or_default();
    let expanded;
    let draft = if head.contains("[pasted") || head.contains("[Pasted") {
        expanded = state.composer.expand(draft);
        &expanded
    } else {
        draft
    };
    slash_command(draft).is_some_and(|(name, _)| command_target(state, name).is_some())
}

/// Whether the draft is `/search` or `/return`, which leave the transcript
/// where the reader scrolled it: that place is what a jump remembers.
pub(crate) fn keeps_place(state: &AppState) -> bool {
    state.composer.mode() == crate::composer::Mode::Prompt
        && slash_command(state.composer.draft())
            .is_some_and(|(name, _)| matches!(name, "search" | "return"))
}

/// Run the slash command in the draft. `None` when the draft is not one.
pub(crate) fn dispatch(state: &mut AppState) -> Option<Vec<Effect>> {
    let draft = state.composer.expand(state.composer.draft());
    let (name, arguments) = slash_command(&draft)
        .map(|(name, arguments)| (name.to_string(), arguments.trim().to_string()))?;
    let target = command_target(state, &name)?;
    if matches!(target, CommandTarget::Login) {
        state.composer.editor_mut().take();
        warn(state, "Use /connect instead of /login");
        return Some(Vec::new());
    }
    if let CommandTarget::Builtin(spec) = target {
        if spec.name == "connect" && !arguments.is_empty() {
            // An API key never enters the prompt history.
            state.composer.editor_mut().take();
        } else {
            state.composer.take_for_command();
        }
        state.notice = None;
        if !commands::available(state.unsupported, spec.name) {
            tell(
                state,
                &format!("/{} is not available in this build", spec.name),
            );
            return Some(Vec::new());
        }
        return Some(run(state, spec, &arguments));
    }
    if matches!(target, CommandTarget::Server) {
        state.composer.take_for_command();
        return Some(server_command(state, name, arguments));
    }
    let session_id = state.active_session()?.to_string();
    state.composer.take_for_command();
    state.notice = None;
    let input = (!arguments.is_empty()).then_some(arguments);
    Some(crate::update::launch_definition(
        state,
        &session_id,
        &name,
        input,
    ))
}

/// The exact `command` input of the newest shell call in the session.
fn copy_command(state: &mut AppState) -> Vec<Effect> {
    let Some(session_id) = session(state, "copy-command") else {
        return Vec::new();
    };
    let command = state
        .transcript
        .messages(&session_id)
        .iter()
        .rev()
        .find_map(|message| match &message.kind {
            crate::MessageKind::Assistant(assistant) => {
                assistant.content.iter().rev().find_map(|part| match part {
                    crate::AssistantPart::Tool(tool)
                        if matches!(tool.name.as_str(), "shell" | "bash") =>
                    {
                        match &tool.input {
                            crate::ToolInput::Ready(input) => {
                                input.get("command")?.as_str().map(str::to_owned)
                            }
                            crate::ToolInput::Streaming(_) => None,
                        }
                    }
                    _ => None,
                })
            }
            _ => None,
        });
    match command {
        Some(text) => vec![Effect::CopyText { text }],
        None => {
            tell(state, "no shell command to copy");
            Vec::new()
        }
    }
}

fn copy(state: &mut AppState) -> Vec<Effect> {
    if session(state, "copy").is_none() {
        return Vec::new();
    }
    if state.blocks().is_empty() {
        tell(state, "nothing to copy");
        return Vec::new();
    }
    vec![Effect::CopyTranscript]
}

fn quiet(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    state.quiet = match arguments {
        "" => !state.quiet,
        "on" => true,
        "off" => false,
        _ => {
            warn(state, "usage: /quiet [on|off]");
            return Vec::new();
        }
    };
    if state.quiet {
        tell(
            state,
            "quiet: successful background task notes are hidden; /quiet turns them back",
        );
    } else {
        tell(state, "quiet off");
    }
    Vec::new()
}

/// Runs `/name` with no arguments, as a `/settings` row does, without
/// touching the draft or the prompt history.
pub(crate) fn run_named(state: &mut AppState, name: &str) -> Vec<Effect> {
    let Some(spec) = commands::find(name) else {
        return Vec::new();
    };
    if !commands::available(state.unsupported, spec.name) {
        tell(
            state,
            &format!("/{} is not available in this build", spec.name),
        );
        return Vec::new();
    }
    run(state, spec, "")
}

fn run(state: &mut AppState, spec: &CommandSpec, arguments: &str) -> Vec<Effect> {
    if spec.scope == Scope::Server {
        return server_command(state, spec.name.to_string(), arguments.to_string());
    }
    match spec.name {
        "delivery" => delivery(state, arguments),
        "pending" => pending(state),
        "recover-draft" => vec![Effect::RecoverDraft],
        "help" => push_overlay(state, Overlay::Help),
        "exit" => vec![Effect::Quit],
        "settings" => push_overlay(state, Overlay::Settings),
        "theme" => theme(state, arguments),
        "mode" => screen(state, arguments),
        "new" => new_session(state),
        "home" => crate::home::show(state),
        "sessions" => open_filtered(state, Overlay::Sessions, arguments),
        "rename" => rename(state, arguments),
        "fork" => session(state, "fork")
            .map(|session_id| vec![Effect::ForkSession { session_id }])
            .unwrap_or_default(),
        "export" => export(state, arguments),
        "tasks" => push_overlay(state, Overlay::Agents),
        "questions" => {
            let mut effects = push_overlay(state, Overlay::Questions);
            effects.push(Effect::FetchQuestions);
            effects
        }
        "goal" => goal(state, arguments),
        "btw" => btw(state, arguments),
        "undo" => undo(state),
        "redo" => session(state, "redo")
            .map(|session_id| vec![Effect::Redo { session_id }])
            .unwrap_or_default(),
        "compact" => {
            let Some(session_id) = session(state, "compact") else {
                return Vec::new();
            };
            tell(state, "compacting the session");
            vec![Effect::Compact { session_id }]
        }
        "interrupt" => session(state, "interrupt")
            .map(|session_id| vec![Effect::Interrupt { session_id }])
            .unwrap_or_default(),
        "retry" => session(state, "retry")
            .map(|session_id| vec![Effect::RetryNow { session_id }])
            .unwrap_or_default(),
        "models" => models(state, arguments),
        "skills" => open_filtered(state, Overlay::Skills, arguments),
        "inspect" => push_overlay(state, Overlay::Inspect),
        "search" => push_overlay(state, Overlay::Search),
        "return" => crate::update::return_to_reading(state),
        "quiet" => quiet(state, arguments),
        "copy" => copy(state),
        "copy-command" => copy_command(state),
        "mcp" => mcp(state, arguments),
        "stem" => stem(state, arguments),
        "aclp" => aclp(state, arguments),
        "connect" => connect(state, arguments),
        "diff" => session(state, "diff")
            .map(|session_id| vec![Effect::FetchDiff { session_id }])
            .unwrap_or_default(),
        "effort" => effort(state, arguments),
        "workflows" => push_overlay(state, Overlay::Workflows),
        "approvals" => push_overlay(state, Overlay::Approvals),
        "fast" => fast(state, arguments),
        "cd" => change_directory(state, arguments),
        _ => Vec::new(),
    }
}

/// Show informational feedback above the status line.
pub(crate) fn tell(state: &mut AppState, text: &str) {
    state.set_notice(Notice::info(text));
}

/// [`tell`] for a failure or a rejected command.
pub(crate) fn warn(state: &mut AppState, text: &str) {
    state.set_notice(Notice::error(text));
}

/// A skill or server command runs in the active session, or in a new one
/// that it starts.
fn server_command(state: &mut AppState, name: String, text: String) -> Vec<Effect> {
    if let Some(session_id) = state.active_session.clone() {
        return vec![Effect::RunCommand {
            session_id,
            name,
            text,
        }];
    }
    if state.creating.is_some() {
        return Vec::new();
    }
    let line = if text.is_empty() {
        format!("/{name}")
    } else {
        format!("/{name} {text}")
    };
    state.creating = Some(line.clone());
    vec![Effect::CreateSession {
        text: line,
        agent: None,
        model: None,
    }]
}

/// The active session, or a notice that the command needs one.
fn session(state: &mut AppState, name: &str) -> Option<String> {
    let session_id = state.active_session.clone();
    if session_id.is_none() {
        warn(
            state,
            &format!("/{name} needs a session; send a prompt to start one"),
        );
    }
    session_id
}

fn screen(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    let mode = match arguments {
        "" => None,
        "fullscreen" => Some(ScreenMode::Fullscreen),
        "inline" => Some(ScreenMode::Inline),
        other => {
            state.set_notice(Notice::error(format!(
                "/mode takes fullscreen or inline, not {other}"
            )));
            return Vec::new();
        }
    };
    vec![Effect::SetScreen { mode }]
}

fn theme(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    if arguments.is_empty() {
        return push_overlay(state, Overlay::Themes);
    }
    if !THEMES.iter().any(|(name, _)| *name == arguments) {
        warn(
            state,
            &format!("/theme takes auto, truecolor, 256, 16 or mono, not {arguments}"),
        );
        return Vec::new();
    }
    set_theme(state, arguments)
}

/// Leave the session for a fresh one created by the next prompt, carrying its
/// agent.
fn stem(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    match arguments.trim() {
        "" => push_overlay(state, Overlay::Stems),
        "new" => germinate(state),
        _ => {
            warn(state, "usage: /stem [new]");
            Vec::new()
        }
    }
}

/// A new session whose agent interviews the user and writes a stem.
pub(crate) fn germinate(state: &mut AppState) -> Vec<Effect> {
    if state.creating.is_some() {
        return Vec::new();
    }
    new_session(state);
    let text = "I want to create a stem.".to_string();
    state.creating = Some(text.clone());
    vec![Effect::CreateSession {
        text,
        agent: Some("stem".to_string()),
        model: None,
    }]
}

fn delivery(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    use plasma_protocol::InputIntent;
    let intent = match arguments {
        "steer" => InputIntent::Steer,
        "queue" => InputIntent::Queue,
        "" => {
            let label = match state.composer.delivery() {
                InputIntent::Steer => "steer",
                InputIntent::Queue => "queue",
            };
            tell(
                state,
                &format!(
                    "delivery: {label}. use /delivery steer or /delivery queue for future prompts."
                ),
            );
            return Vec::new();
        }
        _ => {
            warn(state, "usage: /delivery [steer|queue]");
            return Vec::new();
        }
    };
    state.composer.set_delivery(intent);
    tell(
        state,
        if intent == InputIntent::Steer {
            "future prompts steer the next step when running."
        } else {
            "future prompts queue for the next turn."
        },
    );
    Vec::new()
}

fn pending(state: &mut AppState) -> Vec<Effect> {
    let prompts = state.pending_prompts();
    let mut lines = Vec::new();
    for prompt in prompts {
        lines.push(format!(
            "{} — {} attachment(s)\n{}",
            prompt.label, prompt.attachments, prompt.text
        ));
    }
    if let Some(session_id) = state.active_session() {
        for entry in state
            .composer
            .pending()
            .filter(|entry| entry.session_id == session_id)
        {
            for file in &entry.files {
                lines.push(format!("attachment: {} (local file)", file.path));
            }
        }
        for item in state
            .queued
            .values()
            .filter(|item| item.session_id == session_id && !item.synthetic)
        {
            lines.extend(item.files.iter().map(|file| format!("attachment: {file}")));
        }
    }
    if lines.is_empty() {
        lines.push("no pending prompts.".to_string());
    }
    state.pending_details = Some(lines.join("\n\n"));
    push_overlay(state, Overlay::Answer)
}

pub(crate) fn leave_session(state: &mut AppState) {
    state.home_on = false;
    state.retry_notice = None;
    if state.active_session.take().is_some() {
        state.input_notice = None;
        state.saved_input_notice = None;
        for (_, _, foreground) in state.input_fetches.values_mut() {
            *foreground = false;
        }
        state.composer.deselect();
        state.scroll.reset();
        state.reading.clear();
        state.jump = None;
        state.workflow.close_view();
        state.overlays.close(Overlay::Agents);
    }
}

fn new_session(state: &mut AppState) -> Vec<Effect> {
    leave_session(state);
    state.set_notice(Notice::info("new session: the next prompt starts it"));
    Vec::new()
}

fn rename(state: &mut AppState, title: &str) -> Vec<Effect> {
    let Some(session_id) = session(state, "rename") else {
        return Vec::new();
    };
    if !title.is_empty() {
        state.sessions.set_title(&session_id, title.to_string());
    }
    tell(
        state,
        &if title.is_empty() {
            "asking the server for a title".to_string()
        } else {
            format!("renamed to {title}")
        },
    );
    vec![Effect::UpdateSession {
        session_id,
        title: Some(title.to_string()),
        metadata: None,
    }]
}

fn export(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    let format = match arguments {
        "" | "md" | "markdown" => ExportFormat::Markdown,
        "json" => ExportFormat::Json,
        other => {
            warn(state, &format!("/export takes md or json, not {other}"));
            return Vec::new();
        }
    };
    session(state, "export")
        .map(|session_id| vec![Effect::ExportSession { session_id, format }])
        .unwrap_or_default()
}

fn goal(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    let Some(session_id) = session(state, "goal") else {
        return Vec::new();
    };
    let summary = state.sessions.get(&session_id);
    if summary.is_some_and(|summary| summary.parent_id.is_some()) {
        tell(
            state,
            "a goal belongs to the top-level session; open the parent to set it",
        );
        return Vec::new();
    }
    let metadata = summary.and_then(|summary| summary.metadata.clone());
    let current = goal::status(metadata.as_ref()).map(str::to_string);
    let command = goal::parse(arguments);
    let (next, notice) = match command {
        GoalCommand::Status => return push_overlay(state, Overlay::Goal),
        GoalCommand::Clear if current.is_none() => {
            tell(state, "no goal set");
            return Vec::new();
        }
        GoalCommand::Clear => (
            goal::with_goal(metadata.as_ref(), None),
            "goal cleared".to_string(),
        ),
        GoalCommand::Pause if current.as_deref() != Some("active") => {
            warn(state, "only an active goal can be paused");
            return Vec::new();
        }
        GoalCommand::Pause => (
            goal::with_goal(
                metadata.as_ref(),
                goal::with_status(metadata.as_ref(), "paused"),
            ),
            "goal paused".to_string(),
        ),
        GoalCommand::Resume if current.as_deref() != Some("paused") => {
            warn(state, "only a paused goal can be resumed");
            return Vec::new();
        }
        GoalCommand::Resume => (
            goal::with_goal(
                metadata.as_ref(),
                goal::with_status(metadata.as_ref(), "active"),
            ),
            "goal resumed".to_string(),
        ),
        GoalCommand::Set(text) => (
            goal::with_goal(metadata.as_ref(), Some(goal::new_goal(&text))),
            "goal set".to_string(),
        ),
    };
    state.sessions.set_metadata(&session_id, next.clone());
    tell(state, &notice);
    vec![Effect::UpdateSession {
        session_id,
        title: None,
        metadata: Some(next),
    }]
}

fn btw(state: &mut AppState, question: &str) -> Vec<Effect> {
    if question.is_empty() {
        warn(state, "/btw takes a question: /btw <question>");
        return Vec::new();
    }
    let Some(session_id) = session(state, "btw") else {
        return Vec::new();
    };
    state.pending_details = None;
    state.btw = Some((question.to_string(), None));
    let mut effects = push_overlay(state, Overlay::Answer);
    if let Some(surface) = state.overlays.surface_mut(Overlay::Answer) {
        surface.begin();
    }
    effects.push(Effect::Generate {
        session_id,
        question: question.to_string(),
    });
    effects
}

/// Take back the newest server-side prompt of the session.
fn undo(state: &mut AppState) -> Vec<Effect> {
    let Some(session_id) = session(state, "undo") else {
        return Vec::new();
    };
    let last = state
        .transcript
        .messages(&session_id)
        .iter()
        .rev()
        .find_map(|message| match &message.kind {
            MessageKind::User { text } if !message.local && task_notification(text).is_none() => {
                Some((message.id.clone(), text.clone()))
            }
            _ => None,
        });
    let Some((message_id, text)) = last else {
        tell(state, "nothing to undo");
        return Vec::new();
    };
    let queued = state.queued.contains_key(&message_id);
    // Without a revert only a queued prompt can be taken back; a delivered one
    // is refused before its turn is interrupted.
    if !queued
        && state
            .unsupported
            .blocks(plasma_protocol::client::SESSION_REVERT_STAGE.id)
    {
        tell(state, "/undo is not available in this build");
        return Vec::new();
    }
    vec![Effect::Undo {
        queued,
        running: state.sessions.is_running(&session_id),
        session_id,
        message_id,
        text,
    }]
}

/// The values `/name <arg>` can complete, as value and detail, from state the
/// client already holds. Empty for a command without a fixed value set.
pub fn arg_candidates(state: &AppState, name: &str) -> Vec<(String, Option<String>)> {
    let fixed = |vals: &[(&str, &str)]| {
        vals.iter()
            .map(|(v, d)| (v.to_string(), Some(d.to_string())))
            .collect()
    };
    match name {
        "models" => state
            .catalog
            .models
            .items
            .iter()
            .filter(|m| m.enabled)
            .map(|m| (format!("{}/{}", m.provider_id, m.model_id), None))
            .collect(),
        "effort" => current_model(state)
            .map(|m| efforts(state, &m))
            .unwrap_or_default()
            .into_iter()
            .map(|v| (v, None))
            .collect(),
        "sessions" => {
            let mut seen = std::collections::BTreeSet::new();
            state
                .sessions
                .summaries()
                .into_iter()
                .filter_map(|s| s.title.as_deref().filter(|t| !t.is_empty()))
                .filter(|t| seen.insert(*t))
                .map(|t| (t.to_string(), None))
                .collect()
        }
        "skills" => state
            .catalog
            .skills
            .items
            .iter()
            .map(|s| (s.name.clone(), s.description.clone()))
            .collect(),
        "theme" => THEMES
            .iter()
            .map(|(v, d)| (v.to_string(), Some(d.to_string())))
            .collect(),
        "delivery" => fixed(&[
            ("steer", "steer the next step when running"),
            ("queue", "queue for the next turn"),
        ]),
        "stem" => fixed(&[("new", "germinate a stem")]),
        "quiet" | "fast" => fixed(&[("on", ""), ("off", "")]),
        "mode" => fixed(&[("fullscreen", ""), ("inline", "")]),
        "export" => fixed(&[("md", "markdown"), ("json", "")]),
        "review" => fixed(&[("commit", ""), ("branch", ""), ("pr", "")]),
        "goal" => fixed(&[("status", ""), ("clear", ""), ("pause", ""), ("resume", "")]),
        "mcp" => fixed(&[
            ("add", ""),
            ("import", ""),
            ("remove", ""),
            ("login", ""),
            ("logout", ""),
        ]),
        "aclp" => fixed(&[
            ("add", ""),
            ("remove", ""),
            ("enable", ""),
            ("disable", ""),
            ("test", ""),
            ("recent", ""),
        ]),
        _ => Vec::new(),
    }
}

fn open_filtered(state: &mut AppState, overlay: Overlay, query: &str) -> Vec<Effect> {
    let effects = push_overlay(state, overlay);
    if let Some(surface) = state.overlays.surface_mut(overlay) {
        surface.set_filter(query.to_string());
    }
    effects
}

fn models(state: &mut AppState, query: &str) -> Vec<Effect> {
    if let Some(model) = crate::parse_model_slug(query) {
        return switch_model(state, &model.provider_id, &model.id, model.variant);
    }
    if query.is_empty() || !state.catalog.models.loaded {
        let effects = push_overlay(state, Overlay::Models);
        if let Some(surface) = state.overlays.surface_mut(Overlay::Models) {
            surface.set_filter(query.to_string());
        }
        return effects;
    }
    let slugs: Vec<String> = state
        .catalog
        .models
        .items
        .iter()
        .filter(|model| model.enabled)
        .map(crate::overlay::model_key)
        .collect();
    let mut named = slugs
        .iter()
        .filter(|slug| slug.as_str() == query || slug.rsplit('/').next() == Some(query));
    let exact = named.next();
    if let (Some(a), Some(b)) = (exact, named.next()) {
        warn(state, &format!("{query} is ambiguous: {a}, {b}"));
        return Vec::new();
    }
    let Some(slug) = exact.or_else(|| {
        crate::fuzzy::filter(slugs.iter().collect(), query, |slug| slug.as_str())
            .into_iter()
            .next()
    }) else {
        warn(state, &format!("no model matches {query}"));
        return Vec::new();
    };
    let Some((provider, model)) = slug.split_once('/') else {
        return Vec::new();
    };
    let (provider, model) = (provider.to_string(), model.to_string());
    if state.active_session.is_some() {
        tell(state, &format!("model {provider}/{model}"));
    }
    switch_model(state, &provider, &model, None)
}

fn connect(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    if arguments.is_empty() {
        return push_overlay(state, Overlay::Connect);
    }
    let (integration, key) = arguments
        .split_once(char::is_whitespace)
        .map_or((arguments, ""), |(integration, key)| {
            (integration, key.trim())
        });
    if integration == "custom" {
        let mut words = key.split_whitespace();
        let (Some(name), Some(base_url)) = (words.next(), words.next()) else {
            tell(state, "/connect custom <name> <base-url> [key]");
            return Vec::new();
        };
        tell(state, &format!("adding {name} at {base_url}"));
        return vec![Effect::ConnectCustom {
            name: name.to_string(),
            base_url: base_url.to_string(),
            key: words.next().map(str::to_string),
        }];
    }
    // An expired attempt no longer takes a code, so the text is an API key.
    if state
        .oauth
        .as_ref()
        .is_some_and(|pending| pending.expires <= state.connection.now())
    {
        state.oauth = None;
    }
    if let Some(pending) = state.oauth.clone()
        && pending.integration == integration
        && !key.is_empty()
    {
        state.oauth = None;
        tell(state, &format!("connecting {integration}"));
        return vec![Effect::CompleteOAuth {
            integration: integration.to_string(),
            attempt: pending.attempt,
            code: key.to_string(),
        }];
    }
    if key.is_empty() {
        return connect_interactive(state, integration);
    }
    tell(state, &format!("connecting {integration}"));
    vec![Effect::ConnectKey {
        integration: integration.to_string(),
        key: key.to_string(),
    }]
}

/// Connect an integration without a typed key: its OAuth method first, then
/// its login command; a key or environment method says what to provide.
pub(crate) fn connect_interactive(state: &mut AppState, integration: &str) -> Vec<Effect> {
    let methods = state
        .catalog
        .integrations
        .items
        .iter()
        .find(|item| item.id == integration)
        .map(|item| item.methods.clone())
        .unwrap_or_default();
    let method = |kind: &str| {
        methods
            .iter()
            .find(|method| method.kind == kind)
            .and_then(|method| method.id.clone())
    };
    if let Some(method) = method("oauth") {
        tell(state, &format!("connecting {integration}"));
        return vec![Effect::ConnectOAuth {
            integration: integration.to_string(),
            method,
        }];
    }
    if let Some(method) = method("command") {
        tell(
            state,
            &format!("connecting {integration} with its login command"),
        );
        return vec![Effect::ConnectCommand {
            integration: integration.to_string(),
            method,
        }];
    }
    if methods.iter().any(|method| method.kind == "key") || methods.is_empty() {
        tell(
            state,
            &format!("paste the API key: /connect {integration} <key>"),
        );
        return Vec::new();
    }
    tell(
        state,
        &format!("{integration} reads its credentials from the environment"),
    );
    Vec::new()
}

/// The model the next prompt uses: the session's, or the carried pick.
pub(crate) fn current_model(state: &AppState) -> Option<plasma_protocol::ModelRef> {
    match state.active_session() {
        Some(session_id) => state.sessions.get(session_id)?.model_ref.clone(),
        None => state.model_selection.as_ref()?.model.clone(),
    }
}

/// The effort levels a model offers, in catalogue order.
pub(crate) fn efforts(state: &AppState, model: &plasma_protocol::ModelRef) -> Vec<String> {
    state
        .catalog
        .models
        .items
        .iter()
        .find(|item| item.provider_id == model.provider_id && item.model_id == model.id)
        .map(|item| {
            item.variants
                .iter()
                .map(|variant| variant.id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// `/effort` opens the effort picker for the session's model; `/effort <level>`
/// sets one across sessions.
pub(crate) fn effort(state: &mut AppState, name: &str) -> Vec<Effect> {
    let Some(current) = current_model(state) else {
        warn(state, "/effort needs a model; pick one with /models");
        return Vec::new();
    };
    if name.is_empty() {
        return push_overlay(state, Overlay::Effort);
    }
    let offered = efforts(state, &current);
    let variant = name.to_string();
    if state.catalog.models.loaded && !offered.contains(&variant) {
        let slug = format!("{}/{}", current.provider_id, current.id);
        warn(
            state,
            &if offered.is_empty() {
                format!(
                    "{slug} takes no effort levels; declare [[models]] efforts in its cell file, or set discovery = \"litellm\" on a gateway cell"
                )
            } else {
                format!(
                    "{slug} has no effort {variant}; it offers {}",
                    offered.join(", ")
                )
            },
        );
        return Vec::new();
    }
    vec![Effect::SelectModel(plasma_protocol::ModelSelectionUpdate {
        session_id: state.active_session.clone(),
        model: None,
        effort: Some(variant),
    })]
}

/// `/fast` toggles the session's fast mode; `on` and `off` set it.
fn fast(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    let Some(session_id) = session(state, "fast") else {
        return Vec::new();
    };
    let metadata = state
        .sessions
        .get(&session_id)
        .and_then(|summary| summary.metadata.clone());
    let current = metadata
        .as_ref()
        .and_then(|metadata| metadata.get("fast"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let on = match arguments.to_lowercase().as_str() {
        "" => !current,
        "on" => true,
        "off" => false,
        other => {
            warn(state, &format!("/fast takes on or off, not {other}"));
            return Vec::new();
        }
    };
    let mut next = match metadata {
        Some(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    next.insert("fast".to_string(), serde_json::Value::Bool(on));
    let next = serde_json::Value::Object(next);
    state.sessions.set_metadata(&session_id, next.clone());
    tell(
        state,
        if on {
            "fast on: GPT models use the priority tier, which is faster and costs more"
        } else {
            "fast off"
        },
    );
    vec![Effect::UpdateSession {
        session_id,
        title: None,
        metadata: Some(next),
    }]
}

/// `/cd <directory>` moves the session; the server resolves the directory
/// against the session's. Before a session exists it switches the location,
/// resolving a relative directory against the current one here.
fn change_directory(state: &mut AppState, directory: &str) -> Vec<Effect> {
    if directory.is_empty() {
        warn(state, "/cd takes a directory: /cd <directory>");
        return Vec::new();
    }
    if let Some(session_id) = state.active_session.clone() {
        tell(state, &format!("moving the session to {directory}"));
        return vec![Effect::MoveSession {
            session_id,
            directory: directory.to_string(),
        }];
    }
    let directory = resolve_directory(state.location.directory(), directory);
    state.set_notice(Notice::info(format!("switching to {directory}")));
    vec![Effect::ChangeLocation { directory }]
}

/// Join a relative directory onto `base` and drop its `.` and `..` parts. An
/// absolute, `~` or `$NAME` directory is kept for the client to expand.
fn resolve_directory(base: Option<&str>, directory: &str) -> String {
    use std::path::{Component, Path, PathBuf};
    let path = Path::new(directory);
    if path.is_absolute()
        || directory == "~"
        || directory.starts_with("~/")
        || directory.starts_with('$')
    {
        return directory.to_string();
    }
    let Some(base) = base else {
        return directory.to_string();
    };
    let joined = Path::new(base).join(path);
    let resolved = joined
        .components()
        .fold(PathBuf::new(), |mut resolved, part| {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                other => resolved.push(other),
            }
            resolved
        });
    resolved.to_string_lossy().into_owned()
}

fn mcp(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    let (verb, name) = arguments
        .split_once(char::is_whitespace)
        .map_or((arguments, ""), |(v, n)| (v, n.trim()));
    match (verb, name) {
        ("", "") => push_overlay(state, Overlay::Mcp),
        ("add", "") => crate::manage::open_mcp(state, None),
        ("import", "") => crate::manage::open_import(state),
        ("remove", n) if !n.is_empty() => {
            tell(state, &format!("removing {n}"));
            vec![Effect::RemoveMcp {
                name: n.to_string(),
            }]
        }
        ("login", n) if !n.is_empty() => {
            tell(state, &format!("logging in to {n}"));
            vec![Effect::LoginMcp {
                name: n.to_string(),
            }]
        }
        ("logout", n) if !n.is_empty() => {
            tell(state, &format!("logging out of {n}"));
            vec![Effect::LogoutMcp {
                name: n.to_string(),
            }]
        }
        _ => {
            warn(state, "usage: /mcp [add|import|remove|login|logout <name>]");
            Vec::new()
        }
    }
}

fn aclp(state: &mut AppState, arguments: &str) -> Vec<Effect> {
    let (verb, name) = arguments
        .split_once(char::is_whitespace)
        .map_or((arguments, ""), |(v, n)| (v, n.trim()));
    match (verb, name) {
        ("", "") => push_overlay(state, Overlay::Aclp),
        ("add", "") => crate::manage::open_aclp(state),
        ("remove", n) if !n.is_empty() => {
            tell(state, &format!("removing {n}"));
            vec![Effect::RemoveAclp {
                name: n.to_string(),
            }]
        }
        ("recent", "") => {
            aclp_recent(state, None, "");
            Vec::new()
        }
        ("enable" | "disable", n) if !n.is_empty() => {
            let enabled = verb == "enable";
            tell(
                state,
                &format!("{} {n}", if enabled { "enabling" } else { "disabling" }),
            );
            vec![Effect::SetAclp {
                name: n.to_string(),
                enabled,
            }]
        }
        ("test", n) if !n.is_empty() => {
            tell(state, &format!("testing {n}"));
            vec![Effect::TestAclp {
                name: n.to_string(),
            }]
        }
        _ => {
            warn(
                state,
                "usage: /aclp [add|remove <name>|enable <name>|disable <name>|test <name>|recent]",
            );
            Vec::new()
        }
    }
}

/// The newest decisions of this session, of one server or of all, under
/// `head` when it is not empty.
pub(crate) fn aclp_recent(state: &mut AppState, only: Option<&str>, head: &str) {
    let notes: Vec<_> = state
        .active_session
        .as_deref()
        .map(|sid| state.transcript.hooks(sid))
        .unwrap_or_default()
        .into_iter()
        .rev()
        .filter(|note| only.is_none_or(|n| note.actor == n))
        .collect();
    let lines: Vec<String> = notes.iter().take(12).map(|note| hook_line(note)).collect();
    let skipped = notes.len().saturating_sub(12);
    let older = state
        .active_session
        .as_deref()
        .is_some_and(|sid| state.transcript.truncated(sid));
    let body = match (lines.is_empty(), older) {
        (true, false) => "no ACLP decisions in this session".to_string(),
        (true, true) => "no ACLP decisions in the loaded messages; older messages are not loaded, scroll up to load them".to_string(),
        (false, false) => lines.join("\n"),
        (false, true) => format!(
            "{}\nolder messages are not loaded; scroll up to load them",
            lines.join("\n")
        ),
    };
    let body = if skipped > 0 {
        format!("{body}\n{skipped} older loaded decisions not shown (latest 12 only)")
    } else {
        body
    };
    let text = if head.is_empty() {
        body
    } else {
        format!("{head}\n{body}")
    };
    match state.active_session.clone() {
        Some(sid) => {
            let now = state.connection.now();
            state.transcript.append_notice(&sid, now, &text);
        }
        None => tell(state, &text),
    }
}

/// One line per decision, for `/aclp recent`; the transcript shows the body.
pub(crate) fn hook_line(note: &crate::transcript::HookNote) -> String {
    use crate::transcript::HookEffect;
    let what = match &note.effect {
        HookEffect::Deny { reason } => format!("denied {}: {reason}", note.method),
        HookEffect::Allow => format!("allowed {}", note.method),
        HookEffect::Rewrite { tool, .. } => format!(
            "rewrote {} arguments",
            tool.as_deref().unwrap_or("the tool")
        ),
        HookEffect::Context {
            lines,
            bytes,
            truncated,
        } => format!(
            "injected {} line{} ({bytes} bytes) at {}: {}{}",
            lines.len(),
            if lines.len() == 1 { "" } else { "s" },
            note.method,
            lines.join(" / "),
            if *truncated {
                " [the kernel cut the rest; it was never sent]"
            } else {
                ""
            }
        ),
        HookEffect::Failed { reason, count } => {
            format!("{count} failed deliveries at {}: {reason}", note.method)
        }
    };
    format!("{}: {what}", note.actor)
}
