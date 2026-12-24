use crate::{
    layout, sanitise,
    theme::{TextRole, Theme},
    wiring::LaunchArgs,
};
use plasma_tui_core::{CatalogPart, Effect, Msg};
use ratatui::text::{Line, Span};
use std::path::Path;

pub(crate) struct Sandbox(String);

impl Sandbox {
    pub(crate) fn from_args(args: &LaunchArgs) -> Result<Option<Self>, String> {
        let Some(status) = &args.sandbox else {
            return Ok(None);
        };
        let status = sanitise::one_line(status);
        if status.is_empty()
            || !args
                .directory
                .as_deref()
                .is_some_and(|p| Path::new(p).is_absolute())
            || !args.data_dir.as_deref().is_some_and(Path::is_absolute)
        {
            return Err(
                "sandbox requires a status, staging directory and private data directory".into(),
            );
        }
        Ok(Some(Self(format!("SANDBOX  {status}"))))
    }

    pub(crate) fn footer(
        &self,
        width: u16,
        theme: Theme,
        rest: impl FnOnce(u16) -> Line<'static>,
    ) -> Line<'static> {
        let label = if width < 52 {
            layout::fit_end("SANDBOX", usize::from(width), "")
        } else {
            let cap = (usize::from(width) / 3)
                .clamp(12, 26)
                .min(usize::from(width));
            layout::fit_end(&self.0, cap, theme.overflow())
        };
        let mut line = Line::from(Span::styled(label, theme.style(TextRole::SandboxBorder)));
        let used = u16::try_from(layout::measured(&line)).unwrap_or(width);
        let room = width.saturating_sub(used.saturating_add(2));
        if room > 0 {
            line.spans.push(Span::raw("  "));
            line.spans.extend(rest(room).spans);
        }
        line
    }
}

pub(crate) fn intercept(effect: &Effect) -> Option<Msg> {
    const DENIED: &str = "unavailable in sandbox mode";
    let catalog = |part| Msg::CatalogFailed {
        part,
        error: DENIED.into(),
    };
    let message = match effect {
        Effect::AdmitPrompt {
            client_id, files, ..
        } if !files.is_empty() => Msg::PromptRejected {
            client_id: client_id.clone(),
            reason: format!("host attachments are {DENIED}"),
        },
        Effect::FetchVcs => Msg::VcsLoaded { branch: None },
        Effect::FetchAgents => Msg::AgentsLoaded(vec![]),
        Effect::FetchCommands => Msg::CommandsLoaded(vec![]),
        Effect::FetchSkills => catalog(CatalogPart::Skills),
        Effect::FetchIntegrations => catalog(CatalogPart::Integrations),
        Effect::RunShell {
            session_id, queued, ..
        } => Msg::ShellFinished {
            session_id: session_id.clone(),
            queued: queued.clone(),
            result: Err(DENIED.into()),
        },
        Effect::FindFiles { .. }
        | Effect::RunCommand { .. }
        | Effect::FetchDiff { .. }
        | Effect::MoveSession { .. }
        | Effect::ChangeLocation { .. }
        | Effect::RestartTask { .. }
        | Effect::SetSkillSettings(_)
        | Effect::SetCompactionAt(_) => Msg::Notice {
            text: DENIED.into(),
            error: true,
        },
        Effect::FetchMcpConfig { .. }
        | Effect::SaveMcp { .. }
        | Effect::RemoveMcp { .. }
        | Effect::LoginMcp { .. }
        | Effect::LogoutMcp { .. }
        | Effect::ToggleMcp { .. }
        | Effect::ConnectKey { .. }
        | Effect::ConnectCustom { .. } => Msg::ManageFailed {
            message: DENIED.into(),
        },
        Effect::CreateSession { .. }
        | Effect::FetchSessions { .. }
        | Effect::FetchSession { .. }
        | Effect::FetchMessages { .. }
        | Effect::FetchActive { .. }
        | Effect::FetchForms { .. }
        | Effect::FetchQuestions { .. }
        | Effect::FetchTasks { .. }
        | Effect::CancelTasks { .. }
        | Effect::FetchLocation
        | Effect::FetchConfig
        | Effect::FetchMcp
        | Effect::FetchModels
        | Effect::AdmitPrompt { .. }
        | Effect::Interrupt { .. }
        | Effect::FetchModelSelection
        | Effect::SelectModel(_)
        | Effect::ReplyForm { .. }
        | Effect::CancelForm { .. }
        | Effect::SetScreen { .. }
        | Effect::Quit
        | Effect::PersistSettings { .. }
        | Effect::UpdateSession { .. }
        | Effect::Compact { .. }
        | Effect::RetryNow { .. }
        | Effect::FetchSkillSettings
        | Effect::SetResourceSettings(_) => return None,
    };
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use plasma_protocol::InputIntent;
    use plasma_tui_core::AttachedFile;

    #[test]
    fn sandbox_launch_has_no_implicit_host_paths() -> Result<(), String> {
        let mut args = LaunchArgs::default();
        assert!(Sandbox::from_args(&args)?.is_none());
        args.sandbox = Some("alpine:3.23".into());
        assert!(Sandbox::from_args(&args).is_err());
        let base = std::env::temp_dir();
        args.directory = Some(base.join("stage").display().to_string());
        assert!(Sandbox::from_args(&args).is_err());
        args.data_dir = Some(base.join("data"));
        let sandbox = Sandbox::from_args(&args)?.ok_or("missing sandbox")?;
        let footer = |width| {
            sandbox
                .footer(width, Theme::default(), |_| Line::from("ready"))
                .to_string()
        };
        assert_eq!(footer(80), "SANDBOX  alpine:3.23  ready");
        assert_eq!(footer(7), "SANDBOX");
        assert_eq!(footer(50), "SANDBOX  ready");
        let long = Sandbox("SANDBOX  ghcr.io/my-org/very-long-sandbox-image:2026-04".into());
        for glyph in [
            crate::theme::GlyphTier::Blocks,
            crate::theme::GlyphTier::Ascii,
        ] {
            let t = Theme::new(crate::theme::ColorTier::TrueColor, glyph);
            let mut rest_room = 0u16;
            let line = long.footer(80, t, |room| {
                rest_room = room;
                Line::from("ready")
            });
            assert!(rest_room >= 52, "room={rest_room}");
            let rendered = line.to_string();
            assert!(rendered.contains(t.overflow()), "{rendered:?}");
            if glyph == crate::theme::GlyphTier::Ascii {
                assert!(rendered.is_ascii(), "{rendered:?}");
            }
        }
        let theme = Theme::new(
            crate::theme::ColorTier::Ansi16,
            crate::theme::GlyphTier::Blocks,
        );
        assert_eq!(
            theme.with_sandbox(true).composer_border().fg,
            Some(ratatui::style::Color::LightBlue)
        );
        assert_ne!(
            theme.composer_border(),
            theme.with_sandbox(true).composer_border()
        );
        args.sandbox = Some("  \n ".into());
        assert!(Sandbox::from_args(&args).is_err());
        Ok(())
    }

    #[test]
    fn plain_text_and_private_sessions_are_allowed_but_host_attachments_are_rejected() {
        let prompt = |files| Effect::AdmitPrompt {
            client_id: "client".into(),
            prompt_id: "p".into(),
            session_id: "s".into(),
            intent: InputIntent::Queue,
            text: "look at @example".into(),
            files,
        };
        assert!(intercept(&prompt(vec![])).is_none());
        assert!(intercept(&Effect::FetchSessions { usage_limit: 50 }).is_none());
        let file = AttachedFile {
            path: "example".into(),
            absolute: "/example".into(),
            start: 8,
            end: 16,
        };
        assert!(
            matches!(intercept(&prompt(vec![file])), Some(Msg::PromptRejected { client_id, .. }) if client_id == "client")
        );
    }

    #[test]
    fn a_refused_shell_command_names_its_session_and_its_pending_row() {
        let msg = intercept(&Effect::RunShell {
            session_id: "s".into(),
            command: "echo test".into(),
            background: false,
            queued: Some("shell-1".into()),
        });
        assert!(
            matches!(&msg, Some(Msg::ShellFinished { session_id, queued: Some(row), result: Err(_) })
                if session_id == "s" && row == "shell-1"),
            "{msg:?}"
        );
    }

    #[test]
    fn host_shell_discovery_and_setup_never_reach_the_client() {
        for effect in [
            Effect::RunShell {
                session_id: "s".into(),
                command: "echo test".into(),
                background: false,
                queued: None,
            },
            Effect::FindFiles {
                query: "example".into(),
            },
            Effect::FetchVcs,
            Effect::FetchDiff {
                session_id: "s".into(),
            },
            Effect::ChangeLocation {
                directory: "/other".into(),
            },
            Effect::FetchSkills,
            Effect::FetchIntegrations,
        ] {
            assert!(intercept(&effect).is_some(), "{effect:?}");
        }
    }
}
