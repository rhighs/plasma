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
            match state.overlays.pop() {
                Some(Overlay::Form) => state.manage.form = None,
                Some(Overlay::Settings) => state.settings_custom = Default::default(),
                _ => {}
            }
            state.manage.confirm = None;
            Vec::new()
        }
        Msg::OverlayFilter { filter } => {
            state.manage.confirm = None;
            let changed = if let Some(surface) = state.overlays.top_surface_mut()
                && surface.kind().filterable()
            {
                surface.set_filter(filter);
                true
            } else {
                false
            };
            if changed {
                let rows = state
                    .overlays
                    .top_surface()
                    .map(|surface| surface_rows(state, surface).len())
                    .unwrap_or(0);
                skip_titles(state, 1, rows);
            }
            Vec::new()
        }
        Msg::OverlayMove { delta } => {
            state.manage.confirm = None;
            overlay_move(state, delta)
        }
        Msg::OverlayAccept => {
            state.manage.confirm = None;
            overlay_accept(state, false)
        }
        Msg::OverlaySideways { delta } => overlay_sideways(state, delta),
        Msg::SessionsScope => {
            if state
                .overlays
                .top_surface()
                .is_some_and(|surface| surface.kind() == Overlay::Sessions)
            {
                state.sessions.here_only = !state.sessions.here_only;
                if let Some(surface) = state.overlays.surface_mut(Overlay::Sessions) {
                    surface.reset_selection();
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
        Msg::CompactionAtSaved(at) => {
            preserve_settings_selection(state, |state| {
                let mut c = state.location.config.compaction.unwrap_or_default();
                c.at = Some(at);
                state.location.config.compaction = Some(c);
            });
            tell(state, &format!("compacts at {at}% of the window"));
            Vec::new()
        }
        Msg::ResourceSettingsSaved(settings) => {
            let onoff = if settings.enabled { "on" } else { "off" };
            let scope = if settings.persisted {
                ""
            } else {
                "; session only"
            };
            let prefix = if settings.environment == "sandbox" {
                "sandbox resource governor"
            } else {
                "resource governor"
            };
            let cpu = crate::settings::format_cpu_budget(&settings.cpu);
            tell(
                state,
                &format!(
                    "{prefix} {onoff} ({} mem, {cpu} cpu{scope})",
                    settings.memory
                ),
            );
            preserve_settings_selection(state, |state| {
                if let Some(status) = settings.status.clone() {
                    state.resource_status = Some(status);
                }
                state.resources_live_seen = true;
                state.location.config.resources = Some(settings);
            });
            Vec::new()
        }
        Msg::SkillSettingsLoaded { settings, saved } => {
            preserve_settings_selection(state, |state| {
                state.skill_settings = Some(settings);
            });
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
            Some(Overlay::Agents) if key == 'x' => agent_overlay_stop(state),
            Some(Overlay::Agents) if key == 'r' => agent_overlay_restart(state),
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
            if state
                .manage
                .form
                .as_ref()
                .is_some_and(|f| matches!(f.kind, crate::manage::Kind::ConnectChoice { .. }))
            {
                state.manage.form = None;
                if state.overlays.top() == Some(Overlay::Form) {
                    state.overlays.pop();
                }
            }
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
                if !attempt.instructions.trim().is_empty() {
                    let _ = crate::manage::open_connect_oauth_code(
                        state,
                        &integration,
                        &attempt.attempt_id,
                    );
                }
            }
            tell(state, &message);
            vec![Effect::AwaitOAuth {
                integration,
                attempt: attempt.attempt_id,
            }]
        }
        Msg::IntegrationConnected { integration } => {
            if state
                .oauth
                .as_ref()
                .is_some_and(|pending| pending.integration == integration)
            {
                state.oauth = None;
            }
            if state.manage.form.as_ref().is_some_and(|f| f.is_connect()) {
                state.manage.form = None;
                if state.overlays.top() == Some(Overlay::Form) {
                    state.overlays.pop();
                }
            }
            tell(state, &format!("connected {integration}"));
            state.catalog.integrations.begin();
            state.catalog.models.begin();
            state.catalog.models.loaded = false;
            vec![Effect::FetchIntegrations, Effect::FetchModels]
        }
        _ => Vec::new(),
    }
}

fn overlay_move(state: &mut AppState, delta: isize) -> Vec<Effect> {
    if let Some(surface) = state.overlays.top_surface_mut()
        && surface.kind() == Overlay::Goal
    {
        surface.scroll_selection(delta);
        return Vec::new();
    }
    let rows = state
        .overlays
        .top_surface()
        .map(|surface| surface_rows(state, surface).len())
        .unwrap_or(0);
    if let Some(surface) = state.overlays.top_surface_mut() {
        surface.move_selection(delta, rows);
    }
    skip_titles(state, delta, rows);
    Vec::new()
}

fn overlay_sideways(state: &mut AppState, delta: isize) -> Vec<Effect> {
    match state.overlays.top() {
        Some(Overlay::Settings) => {
            let id = state
                .overlays
                .top_surface()
                .and_then(|s| surface_rows(state, s).items().get(s.selected()).cloned())
                .map(|row| row.id);
            let setting = id.as_deref().and_then(Setting::from_id);
            match (setting, id.as_deref()) {
                (Some(Setting::SubagentRows), _) => Vec::new(),
                (Some(setting), _) => change_setting(state, setting, delta.signum()),
                (None, Some(id @ "info:reasoning here")) => session_setting(state, id),
                (None, Some(id)) if id.starts_with("skill:") => session_setting(state, id),
                (None, Some("compact:at")) => step_compaction_setting(state, delta.signum()),
                (None, Some(id @ ("res:enabled" | "res:memory" | "res:cpu"))) => {
                    resource_setting_effect(state, id, delta.signum())
                }
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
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

pub(crate) fn set_theme(state: &mut AppState, name: &str) -> Vec<Effect> {
    state.settings.theme = Some(name.to_string());
    tell(state, &format!("theme {name}"));
    vec![Effect::PersistSettings(state.settings.clone())]
}

fn session_setting(state: &mut AppState, id: &str) -> Vec<Effect> {
    let draft = |state: &mut AppState, text: &str| {
        state.overlays.close(Overlay::Settings);
        state.composer.set_draft(text);
        Vec::new()
    };
    match id {
        "info:model" => slash::run_named(state, "models"),
        "info:effort" => slash::run_named(state, "effort"),
        "info:reasoning here" => {
            if let Some(session_id) = state.active_session.clone() {
                state.overlays.toggle_reasoning(&session_id);
            }
            Vec::new()
        }
        "info:goal" => {
            state.settings_custom = Default::default();
            draft(state, "/goal ")
        }
        "info:directory" => {
            if state.sandbox.is_some() {
                tell(state, "working directory is fixed in sandbox mode");
                Vec::new()
            } else {
                state.settings_custom = Default::default();
                draft(state, "/cd ")
            }
        }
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
        "info:agent" => {
            tell(state, "agent type is set when a session starts");
            Vec::new()
        }
        "skill:enabled" | "skill:model" => {
            if state.sandbox.is_some() {
                return Vec::new();
            }
            let Some(mut cur) = state.skill_settings else {
                return Vec::new();
            };
            let patch = if id == "skill:enabled" {
                cur.enabled = !cur.enabled;
                plasma_protocol::SkillSettingsPatch {
                    enabled: Some(cur.enabled),
                    model: None,
                }
            } else {
                cur.model = !cur.model;
                plasma_protocol::SkillSettingsPatch {
                    enabled: None,
                    model: Some(cur.model),
                }
            };
            state.skill_settings = Some(cur);
            vec![Effect::SetSkillSettings(patch)]
        }
        "compact:at" => step_compaction_setting(state, 1),
        "res:enabled" | "res:memory" | "res:cpu" => resource_setting_effect(state, id, 1),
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

fn step_compaction_setting(state: &mut AppState, delta: isize) -> Vec<Effect> {
    if state.sandbox.is_some() {
        return Vec::new();
    }
    let cur = state.location.config.compaction.and_then(|c| c.at);
    let next =
        crate::settings::step_compact_at_with_custom(cur, state.settings_custom.compact_at, delta);
    let mut c = state.location.config.compaction.unwrap_or_default();
    c.at = Some(next);
    state.location.config.compaction = Some(c);
    vec![Effect::SetCompactionAt(next)]
}

fn resource_setting_effect(state: &mut AppState, id: &str, delta: isize) -> Vec<Effect> {
    let mut cur = state.effective_resources();
    let patch = match id {
        "res:enabled" => {
            let next = !cur.enabled;
            cur.enabled = next;
            if let Some(status) = cur.status.as_mut() {
                status.enabled = next;
            }
            if let Some(status) = state.resource_status.as_mut() {
                status.enabled = next;
            }
            plasma_protocol::ResourceSettingsPatch {
                enabled: Some(next),
                ..Default::default()
            }
        }
        "res:memory" => {
            let next = crate::settings::step_resource_memory_with_custom(
                &cur.memory,
                state.settings_custom.resource_memory.as_deref(),
                delta,
            );
            cur.memory = next.clone();
            plasma_protocol::ResourceSettingsPatch {
                memory: Some(next),
                ..Default::default()
            }
        }
        "res:cpu" => {
            let next = crate::settings::step_resource_cpu_with_custom(
                &cur.cpu,
                state.settings_custom.resource_cpu.as_deref(),
                delta,
            );
            cur.cpu = next.clone();
            plasma_protocol::ResourceSettingsPatch {
                cpu: Some(next),
                ..Default::default()
            }
        }
        _ => return Vec::new(),
    };
    state.location.config.resources = Some(cur);
    state.resources_live_seen = true;
    vec![Effect::SetResourceSettings(patch)]
}

pub(super) fn preserve_settings_selection(
    state: &mut AppState,
    mutate: impl FnOnce(&mut AppState),
) {
    let selected_id = state
        .overlays
        .surface(Overlay::Settings)
        .and_then(|surface| {
            surface_rows(state, surface)
                .items()
                .get(surface.selected())
                .cloned()
        })
        .map(|row| row.id);
    mutate(state);
    let Some(surface) = state.overlays.surface(Overlay::Settings).cloned() else {
        return;
    };
    let items = surface_rows(state, &surface);
    let len = items.len();
    if len == 0 {
        return;
    }
    let next = selected_id
        .as_deref()
        .and_then(|id| items.items().iter().position(|row| row.id == id))
        .unwrap_or_else(|| surface.selected().min(len - 1));
    if let Some(surface) = state.overlays.surface_mut(Overlay::Settings) {
        surface.set_selected(next);
    }
    if state.overlays.top() == Some(Overlay::Settings) {
        skip_titles(state, 1, len);
    } else if let Some(pos) = items
        .items()
        .iter()
        .skip(next)
        .position(|row| row.kind != RowKind::Header)
        .map(|offset| next + offset)
        .or_else(|| {
            items
                .items()
                .iter()
                .position(|row| row.kind != RowKind::Header)
        })
        && let Some(surface) = state.overlays.surface_mut(Overlay::Settings)
    {
        surface.set_selected(pos);
    }
}

pub(super) fn capture_settings_custom_missing(state: &mut AppState) {
    if state.settings_custom.compact_at.is_none()
        && let Some(at) = state.location.config.compaction.and_then(|c| c.at)
        && !crate::settings::COMPACT_AT.contains(&at)
    {
        state.settings_custom.compact_at = Some(at);
    }
    let res = state.effective_resources();
    if state.settings_custom.resource_memory.is_none() {
        let mem = res.memory.trim();
        if !mem.is_empty() && !crate::settings::RESOURCE_MEMORY.contains(&mem) {
            state.settings_custom.resource_memory = Some(mem.to_owned());
        }
    }
    if state.settings_custom.resource_cpu.is_none() {
        let cpu = res.cpu.trim();
        if !cpu.is_empty() && !crate::settings::RESOURCE_CPU.contains(&cpu) {
            state.settings_custom.resource_cpu = Some(cpu.to_owned());
        }
    }
}

fn skip_titles(state: &mut AppState, delta: isize, rows: usize) {
    let mut step = delta.signum();
    if step == 0 {
        step = 1;
    }
    for _ in 0..rows {
        let Some(surface) = state
            .overlays
            .top_surface()
            .filter(|s| matches!(s.kind(), Overlay::Settings | Overlay::Help))
        else {
            return;
        };
        let selected = surface.selected();
        let title = surface_rows(state, surface)
            .items()
            .get(selected)
            .is_some_and(|row| row.kind == RowKind::Header);
        if !title {
            return;
        }
        if delta.abs() > 1 {
            if selected == 0 {
                step = 1;
            } else if selected + 1 >= rows {
                step = -1;
            }
        }
        if let Some(surface) = state.overlays.top_surface_mut() {
            surface.move_selection(step, rows);
        }
    }
}

fn change_setting(state: &mut AppState, setting: Setting, delta: isize) -> Vec<Effect> {
    match setting {
        Setting::SubagentRows => crate::manage::open_subagent_rows(state),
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
                effects.push(Effect::FetchSessions { usage_limit: 50 });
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
                if crate::overlay::agent_rows(state).is_empty()
                    && let Some(surface) = state.overlays.surface_mut(overlay)
                {
                    surface.begin();
                }
                effects.push(Effect::FetchSessions { usage_limit: 50 });
            }
            if let Some(active) = state.active_session() {
                let root = crate::overlay::task_tree_root(state, active).to_owned();
                state.tasks.task_refresh_seen.clear();
                effects.push(Effect::FetchTasks { session_id: root });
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
        Overlay::Mcp => {
            state.catalog.mcp.begin();
            if let Some(surface) = state.overlays.surface_mut(overlay) {
                surface.begin();
            }
            effects.push(Effect::FetchMcp);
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
            if state.sandbox.is_none() {
                effects.push(Effect::FetchSkillSettings);
            }
            state.settings_custom = Default::default();
            capture_settings_custom_missing(state);
        }
        Overlay::Questions => effects.push(Effect::FetchQuestions {
            generation: state.requests.generation(),
        }),
        Overlay::Goal | Overlay::Form | Overlay::Import => {}
    }
    if matches!(overlay, Overlay::Help | Overlay::Settings) {
        let rows = state
            .overlays
            .top_surface()
            .map_or(0, |s| surface_rows(state, s).len());
        skip_titles(state, 1, rows);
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
    if kind == Overlay::Goal {
        state.overlays.pop();
        return Vec::new();
    }
    let selected = surface.selected();
    let row = surface_rows(state, surface).items().get(selected).cloned();
    let Some(row) = row else {
        return Vec::new();
    };
    match kind {
        Overlay::Sessions if row.missing => {
            state.set_notice(Notice::error(
                "that session's directory no longer exists; /cd to another directory first"
                    .to_string(),
            ));
            Vec::new()
        }
        Overlay::Agents if row.id.starts_with("task:") => {
            let task_id = row.id.strip_prefix("task:").unwrap_or(&row.id);
            state.overlays.pop();
            let msg = state.tasks.tasks().find(|t| t.id == task_id).map(|task| {
                let fallback = match task.status {
                    plasma_protocol::TaskStatus::Pending
                    | plasma_protocol::TaskStatus::Ready
                    | plasma_protocol::TaskStatus::Blocked => "waiting for resources",
                    _ => "running",
                };
                let detail = task
                    .error
                    .as_deref()
                    .or(task.result.as_deref())
                    .or(task.log.as_deref())
                    .unwrap_or(fallback);
                format!("$ {}: {detail}", task.title)
            });
            if let Some(msg) = msg {
                tell(state, &msg);
            }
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
            let name = crate::composer::sanitize_token(&row.id);
            if !name.is_empty() {
                state.composer.editor_mut().set_mode(crate::Mode::Prompt);
                state.composer.set_draft(format!("/{name} "));
            }
            state.overlays.pop();
            Vec::new()
        }
        Overlay::Help => {
            if row.kind == RowKind::Command {
                let name = crate::composer::sanitize_token(&row.id);
                if !name.is_empty() {
                    state.composer.editor_mut().set_mode(crate::Mode::Prompt);
                    state.composer.set_draft(format!("/{name} "));
                }
                state.overlays.pop();
            }
            Vec::new()
        }
        Overlay::Skills => {
            state.overlays.pop();
            let name = crate::composer::sanitize_token(&row.id);
            if !name.is_empty() {
                state.composer.editor_mut().set_mode(crate::Mode::Prompt);
                state.composer.set_draft(format!("/{name} "));
            }
            Vec::new()
        }
        Overlay::Questions => open_question(state, &row.id),
        Overlay::Form => crate::manage::accept_form(state, selected),
        Overlay::Import => crate::manage::import_accept(state),
        Overlay::Mcp if row.id.starts_with('@') => match row.id.as_str() {
            "@add" => crate::manage::open_mcp(state, None),
            "@import" => crate::manage::open_import(state),
            _ => Vec::new(),
        },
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
        Overlay::Connect => {
            state.overlays.pop();
            slash::connect_interactive(state, &row.id)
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

fn selected_agent_row(state: &AppState) -> Option<crate::overlay::Row> {
    let surface = state.overlays.top_surface()?;
    if surface.kind() != Overlay::Agents {
        return None;
    }
    surface_rows(state, surface)
        .items()
        .get(surface.selected())
        .cloned()
}

fn agent_overlay_stop(state: &mut AppState) -> Vec<Effect> {
    let Some(row) = selected_agent_row(state) else {
        return Vec::new();
    };
    let Some(task) = crate::overlay::agent_row_task(state, &row.id).cloned() else {
        if state.sessions.is_running(&row.id) {
            tell(state, "open session and press esc to interrupt");
        } else {
            tell(state, "task is already finished");
        }
        return Vec::new();
    };
    if matches!(
        task.status,
        plasma_protocol::TaskStatus::Completed
            | plasma_protocol::TaskStatus::Failed
            | plasma_protocol::TaskStatus::Cancelled
            | plasma_protocol::TaskStatus::TimedOut
    ) {
        tell(state, "task is already finished");
        return Vec::new();
    }
    super::session::ask_stop(state, vec![task.id], row.title)
}

fn agent_overlay_restart(state: &mut AppState) -> Vec<Effect> {
    let Some(row) = selected_agent_row(state) else {
        return Vec::new();
    };
    let Some(task) = crate::overlay::agent_row_task(state, &row.id).cloned() else {
        tell(state, "only finished subagent tasks can be restarted");
        return Vec::new();
    };
    if task.kind.as_deref() == Some("shell") {
        tell(state, "shell tasks cannot be restarted");
        return Vec::new();
    }
    if task.kind.as_deref() == Some("resumed") {
        tell(state, "resumed tasks cannot be restarted");
        return Vec::new();
    }
    if !matches!(
        task.status,
        plasma_protocol::TaskStatus::Completed
            | plasma_protocol::TaskStatus::Failed
            | plasma_protocol::TaskStatus::Cancelled
            | plasma_protocol::TaskStatus::TimedOut
    ) || state.sessions.is_running(&row.id)
    {
        tell(state, "task is already running");
        return Vec::new();
    }
    tell(state, &format!("restarting {}", row.title));
    vec![Effect::RestartTask { task_id: task.id }]
}
