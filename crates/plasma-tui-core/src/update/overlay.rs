//! Overlays, inspect views, settings, and MCP/ACLP/integration management.

use super::session::{fetch_active, open_question, select_session, switch_model};
use crate::app::{AppState, CatalogPart, Notice};
use crate::config::ScreenMode;
use crate::msg::{Effect, Msg};
use crate::overlay::{Overlay, RowKind, surface_rows};
use crate::settings::{Setting, step_theme};
use crate::slash::{self, tell};

pub(super) fn reduce_overlay(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::ModelsLoaded(models) => {
            state.catalog.models.succeed(models);
            settle(state, Overlay::Models);
            settle(state, Overlay::Effort);
            Vec::new()
        }
        Msg::AgentsLoaded(agents) => {
            state.catalog.agents.succeed(agents);
            Vec::new()
        }
        Msg::CommandsLoaded(commands) => {
            state.catalog.commands.succeed(commands);
            settle(state, Overlay::Palette);
            Vec::new()
        }
        Msg::CatalogFailed { part, error } => {
            match part {
                CatalogPart::Sessions => state.sessions.fail(error.clone()),
                CatalogPart::Models => state.catalog.models.fail(error.clone()),
                CatalogPart::Agents => state.catalog.agents.fail(error.clone()),
                CatalogPart::Commands => state.catalog.commands.fail(error.clone()),
                CatalogPart::Skills => state.catalog.skills.fail(error.clone()),
                CatalogPart::Mcp => state.catalog.mcp.fail(error.clone()),
                CatalogPart::Aclp => state.catalog.aclp.fail(error.clone()),
                CatalogPart::Integrations => state.catalog.integrations.fail(error.clone()),
            }
            if let Some(surface) = state.overlays.surface_mut(part.overlay()) {
                surface.fail(error);
            }
            Vec::new()
        }
        Msg::ToggleReasoning => {
            if let Some(session_id) = state.active_session.clone() {
                state.overlays.toggle_reasoning(&session_id);
            }
            Vec::new()
        }
        Msg::PushOverlay { overlay } => push_overlay(state, overlay),
        Msg::PopOverlay => {
            state.overlays.pop();
            Vec::new()
        }
        Msg::OverlayFilter { filter } => {
            if let Some(surface) = state.overlays.top_surface_mut() {
                surface.set_filter(filter);
            }
            Vec::new()
        }
        Msg::InspectRefresh => inspect_refresh(state),
        Msg::InspectScroll { delta } => inspect_scroll(state, delta),
        Msg::OverlayMove { delta } => overlay_move(state, delta),
        Msg::OverlayAccept => overlay_accept(state, false),
        Msg::OverlaySideways { delta } => overlay_sideways(state, delta),
        Msg::SessionsScope => {
            if state
                .overlays
                .top_surface()
                .is_some_and(|surface| surface.kind() == Overlay::Sessions)
            {
                state.sessions.here_only = !state.sessions.here_only;
                if let Some(surface) = state.overlays.surface_mut(Overlay::Sessions) {
                    let filter = surface.filter().to_string();
                    surface.set_filter(filter);
                }
            }
            Vec::new()
        }
        Msg::SettingsLoaded(settings) => {
            state.settings = settings;
            Vec::new()
        }
        Msg::SkillsLoaded(skills) => {
            state.catalog.skills.succeed(skills);
            settle(state, Overlay::Skills);
            Vec::new()
        }
        Msg::AclpLoaded(servers) => {
            state.catalog.aclp.succeed(servers);
            settle(state, Overlay::Aclp);
            Vec::new()
        }
        Msg::CompactionAtSaved(at) => {
            let mut c = state.location.config.compaction.unwrap_or_default();
            c.at = Some(at);
            state.location.config.compaction = Some(c);
            tell(state, &format!("compacts at {at}% of the window"));
            Vec::new()
        }
        Msg::SkillSettingsLoaded { settings, saved } => {
            state.skill_settings = Some(settings);
            if !saved {
                return Vec::new();
            }
            let onoff = |on: bool| if on { "on" } else { "off" };
            tell(
                state,
                &format!(
                    "skills {}, model loading {}",
                    onoff(settings.enabled),
                    onoff(settings.model)
                ),
            );
            state.catalog.commands.begin();
            vec![Effect::FetchCommands]
        }
        Msg::AclpChanged => {
            if let Some(surface) = state.overlays.surface_mut(Overlay::Aclp) {
                surface.begin();
            }
            state.catalog.aclp.begin();
            vec![Effect::FetchAclp]
        }
        Msg::AclpTested { name, result } => aclp_tested(state, &name, result),
        Msg::McpLoaded(servers) => {
            state.catalog.mcp.succeed(servers);
            settle(state, Overlay::Mcp);
            Vec::new()
        }
        Msg::IntegrationsLoaded(integrations) => {
            state.catalog.integrations.succeed(integrations);
            settle(state, Overlay::Connect);
            Vec::new()
        }
        Msg::McpConfigLoaded(cfg) => crate::manage::open_mcp(state, Some(&cfg)),
        Msg::McpCandidates(cands) => {
            state.manage.cands = cands;
            settle(state, Overlay::Import);
            Vec::new()
        }
        Msg::McpImported(done) => mcp_imported(state, done),
        Msg::McpSaved { name, edit } => mcp_saved(state, &name, edit),
        Msg::AclpAdded { name } => aclp_added(state, &name),
        Msg::ManageFailed { message } => {
            settle(state, Overlay::Import);
            crate::manage::failed(state, message)
        }
        Msg::FormInsert { value } => {
            let row = state
                .overlays
                .top_surface()
                .map_or(0, crate::overlay::Surface::selected);
            if let Some(form) = state.manage.form.as_mut() {
                form.insert(row, value);
            }
            Vec::new()
        }
        Msg::FormBackspace => {
            let row = state
                .overlays
                .top_surface()
                .map_or(0, crate::overlay::Surface::selected);
            if let Some(form) = state.manage.form.as_mut() {
                form.backspace(row);
            }
            Vec::new()
        }
        Msg::OverlayKey { key } => match state.overlays.top() {
            Some(Overlay::Sessions) if key == 'r' => overlay_accept(state, true),
            Some(overlay) => crate::manage::key(state, overlay, key),
            None => Vec::new(),
        },
        Msg::McpChanged => {
            if let Some(surface) = state.overlays.surface_mut(Overlay::Mcp) {
                surface.begin();
            }
            state.catalog.mcp.begin();
            vec![Effect::FetchMcp]
        }
        Msg::OAuthStarted {
            integration,
            attempt,
        } => {
            let mut message = format!("open {} to connect {integration}", attempt.url);
            if !attempt.instructions.trim().is_empty() {
                message.push_str(&format!("; {}", attempt.instructions));
            }
            if attempt.mode == "code" {
                message.push_str(&format!(
                    "; or paste the code or redirect URL: /connect {integration} <code>"
                ));
                state.oauth = Some(crate::app::OAuthCode {
                    integration: integration.clone(),
                    attempt: attempt.attempt_id.clone(),
                    expires: attempt.time.expires,
                });
            }
            tell(state, &message);
            vec![Effect::AwaitOAuth {
                integration,
                attempt: attempt.attempt_id,
            }]
        }
        Msg::IntegrationConnected { integration } => {
            // However it connected, a code attempt left open for it is spent.
            if state
                .oauth
                .as_ref()
                .is_some_and(|pending| pending.integration == integration)
            {
                state.oauth = None;
            }
            tell(state, &format!("connected {integration}"));
            state.catalog.integrations.begin();
            state.catalog.models.begin();
            state.catalog.models.loaded = false;
            vec![Effect::FetchIntegrations, Effect::FetchModels]
        }
        Msg::InspectContextLoaded { session_id, result } => {
            if state.active_session() == Some(session_id.as_str()) {
                state.inspect_context = Some((session_id, result));
            }
            Vec::new()
        }
        Msg::InspectToolsLoaded { session_id, result } => {
            if state.active_session() == Some(session_id.as_str()) {
                state.inspect_tools = Some((session_id, result));
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn inspect_refresh(state: &mut AppState) -> Vec<Effect> {
    if state.overlays.top() != Some(Overlay::Inspect) {
        return Vec::new();
    }
    state.catalog.mcp.begin();
    let mut effects = vec![Effect::FetchMcp];
    if let Some(session_id) = state.active_session.clone() {
        state.inspect_context = None;
        state.inspect_tools = None;
        effects.push(Effect::FetchInspectContext {
            session_id: session_id.clone(),
        });
        effects.push(Effect::FetchInspectTools { session_id });
    }
    effects
}

fn inspect_scroll(state: &mut AppState, delta: isize) -> Vec<Effect> {
    let Some(surface) = state
        .overlays
        .top_surface()
        .filter(|surface| surface.kind() == Overlay::Inspect && surface.inspect_tab() == 1)
    else {
        return Vec::new();
    };
    let items = state
        .inspect_context
        .as_ref()
        .filter(|(id, _)| Some(id.as_str()) == state.active_session())
        .and_then(|(_, result)| result.as_ref().ok())
        .and_then(|context| {
            context
                .categories
                .iter()
                .filter(|category| category.tokens > 0)
                .nth(surface.selected())
        })
        .map_or(0, |category| category.items.len());
    if let Some(surface) = state.overlays.top_surface_mut() {
        surface.scroll_inspect_items(delta, items);
    }
    Vec::new()
}

fn overlay_move(state: &mut AppState, delta: isize) -> Vec<Effect> {
    let rows = state
        .overlays
        .top_surface()
        .map(|surface| {
            if surface.kind() == Overlay::Inspect {
                match surface.inspect_tab() {
                    1 => state
                        .inspect_context
                        .as_ref()
                        .filter(|(id, _)| Some(id.as_str()) == state.active_session())
                        .and_then(|(_, result)| result.as_ref().ok())
                        .map_or(0, |context| {
                            context
                                .categories
                                .iter()
                                .filter(|category| category.tokens > 0)
                                .count()
                        }),
                    2 => state
                        .inspect_tools
                        .as_ref()
                        .filter(|(id, _)| Some(id.as_str()) == state.active_session())
                        .and_then(|(_, result)| result.as_ref().ok())
                        .map_or(0, |tools| tools.tools.len()),
                    3 => state.catalog.mcp.items.len(),
                    _ => 0,
                }
            } else {
                surface_rows(state, surface).len()
            }
        })
        .unwrap_or(0);
    if let Some(surface) = state.overlays.top_surface_mut() {
        surface.move_selection(delta, rows);
        if surface.kind() == Overlay::Inspect {
            surface.scroll_inspect_items(0, 0);
        }
    }
    skip_titles(state, delta, rows);
    Vec::new()
}

fn overlay_sideways(state: &mut AppState, delta: isize) -> Vec<Effect> {
    match state.overlays.top() {
        Some(Overlay::Inspect) => {
            if let Some(surface) = state.overlays.top_surface_mut() {
                surface.move_inspect_tab(delta);
            }
            Vec::new()
        }
        Some(Overlay::Settings) => {
            let setting = state
                .overlays
                .top_surface()
                .and_then(|s| surface_rows(state, s).items().get(s.selected()).cloned())
                .and_then(|row| Setting::from_id(&row.id));
            let id = state
                .overlays
                .top_surface()
                .and_then(|s| surface_rows(state, s).items().get(s.selected()).cloned())
                .map(|row| row.id);
            match (setting, id.as_deref()) {
                (Some(setting), _) => change_setting(state, setting, delta.signum()),
                (None, Some(id @ ("info:fast" | "info:reasoning here"))) => {
                    session_setting(state, id)
                }
                (None, Some(id)) if id.starts_with("skill:") => session_setting(state, id),
                (None, Some("compact:at")) => {
                    let cur = state.location.config.compaction.and_then(|c| c.at);
                    vec![Effect::SetCompactionAt(crate::settings::step_compact_at(
                        cur,
                        delta.signum(),
                    ))]
                }
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

fn aclp_tested(
    state: &mut AppState,
    name: &str,
    result: Result<plasma_protocol::AclpProbe, String>,
) -> Vec<Effect> {
    let text = match result {
        Ok(p) => {
            let mut lines = vec![format!(
                "{name}: handshake {}",
                p.handshake
                    .map_or_else(|| format!("ok, {} ms", p.ms), |e| format!("failed: {e}"))
            )];
            lines.push(match p.discovery {
                None => format!(
                    "discovery ok{}",
                    p.name.map_or(String::new(), |n| format!(" ({n})"))
                ),
                Some(e) => format!("no discovery document ({e})"),
            });
            if !p.missing.is_empty() {
                lines.push(format!(
                    "the server does not list: {}",
                    p.missing.join(", ")
                ));
            }
            lines.join("\n")
        }
        Err(e) => format!("{name}: {e}"),
    };
    tell(state, &text);
    Vec::new()
}

fn mcp_imported(state: &mut AppState, done: Vec<plasma_protocol::McpImported>) -> Vec<Effect> {
    let ok = done.iter().filter(|d| d.error.is_none()).count();
    let mut text = format!("imported {ok} server{}", if ok == 1 { "" } else { "s" });
    for d in done.iter().filter(|d| d.error.is_some()) {
        text.push_str(&format!(
            "; {}: {}",
            d.id,
            d.error.clone().unwrap_or_default()
        ));
    }
    tell(state, &text);
    state.overlays.close(Overlay::Import);
    state.manage.picks.clear();
    if let Some(surface) = state.overlays.surface_mut(Overlay::Mcp) {
        surface.begin();
    }
    state.catalog.mcp.begin();
    vec![Effect::FetchMcp, Effect::FetchMcpCandidates]
}

fn mcp_saved(state: &mut AppState, name: &str, edit: bool) -> Vec<Effect> {
    state.overlays.close(Overlay::Form);
    state.manage.form = None;
    tell(
        state,
        &format!("{} {name}", if edit { "updated" } else { "added" }),
    );
    if let Some(surface) = state.overlays.surface_mut(Overlay::Mcp) {
        surface.begin();
    }
    state.catalog.mcp.begin();
    vec![Effect::FetchMcp]
}

fn aclp_added(state: &mut AppState, name: &str) -> Vec<Effect> {
    state.overlays.close(Overlay::Form);
    state.manage.form = None;
    tell(state, &format!("added {name}"));
    if let Some(surface) = state.overlays.surface_mut(Overlay::Aclp) {
        surface.begin();
    }
    state.catalog.aclp.begin();
    vec![Effect::FetchAclp]
}

/// Store a theme choice; the runtime applies it with the save.
pub(crate) fn set_theme(state: &mut AppState, name: &str) -> Vec<Effect> {
    state.settings.theme = Some(name.to_string());
    tell(state, &format!("theme {name}"));
    vec![Effect::PersistSettings(state.settings.clone())]
}

/// A `/settings` row below the client settings: it opens what changes it,
/// toggles it in place, or says where it is set.
fn session_setting(state: &mut AppState, id: &str) -> Vec<Effect> {
    let draft = |state: &mut AppState, text: &str| {
        state.overlays.close(Overlay::Settings);
        state.composer.set_draft(text);
        Vec::new()
    };
    match id {
        "info:model" => slash::run_named(state, "models"),
        "info:effort" => slash::run_named(state, "effort"),
        "info:fast" => slash::run_named(state, "fast"),
        "info:reasoning here" => {
            if let Some(session_id) = state.active_session.clone() {
                state.overlays.toggle_reasoning(&session_id);
            }
            Vec::new()
        }
        "info:goal" => draft(state, "/goal "),
        "info:directory" => draft(state, "/cd "),
        "info:branch" => {
            tell(state, "switch branches with git; the status line follows");
            Vec::new()
        }
        "info:configured model" => {
            tell(
                state,
                "set it with plasma config set model <provider>/<model>, then restart plasma",
            );
            Vec::new()
        }
        "info:connection" => {
            tell(state, "events run in-process with the kernel");
            Vec::new()
        }
        "skill:enabled" | "skill:model" => {
            let Some(cur) = state.skill_settings else {
                return Vec::new();
            };
            let patch = if id == "skill:enabled" {
                plasma_protocol::SkillSettingsPatch {
                    enabled: Some(!cur.enabled),
                    model: None,
                }
            } else {
                plasma_protocol::SkillSettingsPatch {
                    enabled: None,
                    model: Some(!cur.model),
                }
            };
            vec![Effect::SetSkillSettings(patch)]
        }
        "compact:at" => {
            let cur = state.location.config.compaction.and_then(|c| c.at);
            vec![Effect::SetCompactionAt(crate::settings::step_compact_at(
                cur, 1,
            ))]
        }
        id if id.starts_with("key:") => {
            tell(
                state,
                "rebind keys under [tui.keybinds] in ~/.plasma/config.toml",
            );
            Vec::new()
        }
        _ => Vec::new(),
    }
}

/// Moves on past a section title of `/settings`, which only names the rows
/// under it.
fn skip_titles(state: &mut AppState, delta: isize, rows: usize) {
    for _ in 0..rows {
        let title = state
            .overlays
            .top_surface()
            .filter(|s| s.kind() == Overlay::Settings)
            .and_then(|s| surface_rows(state, s).items().get(s.selected()).cloned())
            .is_some_and(|row| row.kind == RowKind::Header);
        if !title {
            return;
        }
        if let Some(surface) = state.overlays.top_surface_mut() {
            surface.move_selection(delta.signum(), rows);
        }
    }
}

fn change_setting(state: &mut AppState, setting: Setting, delta: isize) -> Vec<Effect> {
    match setting {
        Setting::Screen => {
            let next = match state.screen {
                ScreenMode::Fullscreen => ScreenMode::Inline,
                ScreenMode::Inline => ScreenMode::Fullscreen,
            };
            state.settings.screen = Some(crate::settings::screen_label(next).to_string());
            vec![
                Effect::SetScreen { mode: Some(next) },
                Effect::PersistSettings(state.settings.clone()),
            ]
        }
        Setting::Thinking => {
            let visible = !state.settings.thinking.unwrap_or(true);
            state.settings.thinking = Some(visible);
            if let Some(session_id) = state.active_session.clone() {
                state.overlays.set_reasoning_visible(&session_id, visible);
            }
            vec![Effect::PersistSettings(state.settings.clone())]
        }
        Setting::Theme => {
            let next = step_theme(state.settings.theme_name(), delta);
            set_theme(state, next)
        }
        Setting::Tools => {
            let next = if state.settings.compact_tools() {
                "full"
            } else {
                "compact"
            };
            state.settings.tools = Some(next.to_string());
            vec![Effect::PersistSettings(state.settings.clone())]
        }
    }
}

pub(crate) fn push_overlay(state: &mut AppState, overlay: Overlay) -> Vec<Effect> {
    state.manage.confirm = None;
    state.overlays.push(overlay);
    let mut effects = Vec::new();
    match overlay {
        Overlay::Sessions => {
            if !state.sessions.loading() {
                if !state.sessions.loaded()
                    && let Some(surface) = state.overlays.surface_mut(overlay)
                {
                    surface.begin();
                }
                state.sessions.begin();
                effects.push(Effect::FetchSessions { limit: 50 });
                effects.push(fetch_active(state));
            }
        }
        Overlay::Models | Overlay::Effort => {
            if overlay == Overlay::Models || !state.catalog.models.loaded {
                if !state.catalog.models.loaded {
                    state.catalog.models.begin();
                    if let Some(surface) = state.overlays.surface_mut(overlay) {
                        surface.begin();
                    }
                }
                effects.push(Effect::FetchModels);
            }
        }
        Overlay::Agents => {
            if !state.sessions.loaded() {
                state.sessions.begin();
                if let Some(surface) = state.overlays.surface_mut(overlay) {
                    surface.begin();
                }
                effects.push(Effect::FetchSessions { limit: 50 });
            }
        }
        Overlay::Palette => {
            if !state.catalog.commands.loaded {
                state.catalog.commands.begin();
                if let Some(surface) = state.overlays.surface_mut(overlay) {
                    surface.begin();
                }
                effects.push(Effect::FetchCommands);
            }
        }
        Overlay::Skills => {
            state.catalog.skills.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchSkills);
            state.catalog.commands.begin();
            effects.push(Effect::FetchCommands);
        }
        Overlay::Inspect => {
            state.inspect_context = None;
            state.inspect_tools = None;
            if let Some(session_id) = state.active_session.clone() {
                effects.push(Effect::FetchInspectContext {
                    session_id: session_id.clone(),
                });
                effects.push(Effect::FetchInspectTools { session_id });
            }
            state.catalog.mcp.begin();
            effects.push(Effect::FetchMcp);
        }
        Overlay::Mcp => {
            state.catalog.mcp.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchMcp);
            effects.push(Effect::FetchMcpCandidates);
        }
        Overlay::Aclp => {
            state.catalog.aclp.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchAclp);
            effects.push(Effect::FetchMcpCandidates);
        }
        Overlay::Connect => {
            state.catalog.integrations.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchIntegrations);
        }
        Overlay::Help => {
            if !state.catalog.commands.loaded && !state.catalog.commands.loading {
                state.catalog.commands.begin();
                effects.push(Effect::FetchCommands);
            }
        }
        Overlay::Settings => {
            if !state
                .unsupported
                .blocks(plasma_protocol::client::SKILL_SETTINGS_GET.id)
            {
                effects.push(Effect::FetchSkillSettings);
            }
        }
        Overlay::Questions => effects.push(Effect::FetchQuestions),
        Overlay::Goal | Overlay::Form | Overlay::Import => {}
    }
    effects
}

pub(super) fn settle(state: &mut AppState, overlay: Overlay) {
    if let Some(surface) = state.overlays.surface_mut(overlay) {
        surface.complete();
    }
}

fn overlay_accept(state: &mut AppState, resume: bool) -> Vec<Effect> {
    let Some(surface) = state.overlays.top_surface() else {
        return Vec::new();
    };
    let kind = surface.kind();
    let selected = surface.selected();
    let row = surface_rows(state, surface).items().get(selected).cloned();
    let Some(row) = row else {
        return Vec::new();
    };
    match kind {
        Overlay::Inspect => Vec::new(),
        Overlay::Sessions if row.missing => {
            state.set_notice(Notice::error(
                "that session's directory no longer exists; /cd to another directory first"
                    .to_string(),
            ));
            Vec::new()
        }
        Overlay::Sessions | Overlay::Agents => {
            let mut effects = select_session(state, &row.id);
            if resume && state.connection.is_connected() {
                effects.push(Effect::RetryNow { session_id: row.id });
            }
            effects
        }
        Overlay::Models => {
            let Some(model) = state
                .catalog
                .models
                .items
                .iter()
                .find(|model| crate::overlay::model_key(model) == row.id)
                .cloned()
            else {
                return Vec::new();
            };
            state.overlays.pop();
            switch_model(state, &model.provider_id, &model.model_id, None)
        }
        Overlay::Palette | Overlay::Help if row.id == "latest" => {
            state.overlays.pop();
            super::follow_transcript(state);
            Vec::new()
        }
        Overlay::Palette => {
            state.composer.set_draft(format!("/{} ", row.id));
            state.overlays.pop();
            Vec::new()
        }
        Overlay::Help => {
            if row.kind == RowKind::Command {
                state.composer.set_draft(format!("/{} ", row.id));
                state.overlays.pop();
            }
            Vec::new()
        }
        Overlay::Skills => {
            state.overlays.pop();
            state.composer.set_draft(format!("/{} ", row.id));
            Vec::new()
        }
        Overlay::Questions => open_question(state, &row.id),
        Overlay::Form => crate::manage::accept_form(state, selected),
        Overlay::Import => crate::manage::import_accept(state),
        Overlay::Mcp if row.id.starts_with('@') => match row.id.as_str() {
            "@add" => crate::manage::open_mcp(state, None),
            "@import" => crate::manage::open_import(state),
            _ => {
                tell(state, "connecting Endurance");
                vec![Effect::ImportMcp {
                    ids: vec!["endurance:endurance".to_owned()],
                }]
            }
        },
        Overlay::Aclp if row.id == "@endurance" => {
            tell(state, "connecting Endurance");
            vec![Effect::AddAclp {
                save: crate::manage::AclpSave {
                    name: "endurance".to_owned(),
                    url: String::new(),
                    events: Vec::new(),
                    delivery: String::new(),
                    token: None,
                    global: true,
                    preset: Some("endurance".to_owned()),
                },
            }]
        }
        Overlay::Aclp if row.id.starts_with('@') => crate::manage::open_aclp(state),
        Overlay::Mcp => {
            let Some(server) = state
                .catalog
                .mcp
                .items
                .iter()
                .find(|server| server.name == row.id)
            else {
                return Vec::new();
            };
            let connect = server.status.status != "connected";
            let name = server.name.clone();
            tell(
                state,
                &format!(
                    "{} {name}",
                    if connect {
                        "connecting"
                    } else {
                        "disconnecting"
                    }
                ),
            );
            vec![Effect::ToggleMcp { name, connect }]
        }
        Overlay::Aclp => {
            let Some(server) = state
                .catalog
                .aclp
                .items
                .iter()
                .find(|server| server.name == row.id)
            else {
                return Vec::new();
            };
            let name = server.name.clone();
            let head = format!(
                "{name}: {} {} {}",
                server.state,
                server.delivery,
                server.events.join(", ")
            );
            crate::slash::aclp_recent(state, Some(&name), &head);
            Vec::new()
        }
        Overlay::Connect => {
            state.overlays.pop();
            let interactive = state
                .catalog
                .integrations
                .items
                .iter()
                .find(|item| item.id == row.id)
                .is_some_and(|item| {
                    item.methods
                        .iter()
                        .any(|method| matches!(method.kind.as_str(), "oauth" | "command"))
                });
            if interactive {
                return slash::connect_interactive(state, &row.id);
            }
            state.composer.set_draft(format!("/connect {} ", row.id));
            Vec::new()
        }
        Overlay::Effort => {
            state.overlays.pop();
            crate::slash::effort(state, &row.id)
        }
        Overlay::Settings => match Setting::from_id(&row.id) {
            Some(setting) => change_setting(state, setting, 1),
            None => session_setting(state, &row.id),
        },
        Overlay::Goal => {
            state.overlays.pop();
            Vec::new()
        }
    }
}
