//! Narrow mobile widths, short terminal heights, and Termux environment checks.

mod common;

use common as fixture;
use plasma_tui::agents;
use plasma_tui::composer;
use plasma_tui::home;
use plasma_tui::layout::{self, StatusInput, measured};
use plasma_tui::overlays;
use plasma_tui::runtime::{Screen, render_screen};
use plasma_tui::terminal;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::goal::{GoalFooter, GoalState};
use plasma_tui_core::{Msg, Overlay, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::text::Line;
use serde_json::json;
use std::collections::HashMap;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const COLORS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];
const GLYPHS: [GlyphTier; 2] = [GlyphTier::Blocks, GlyphTier::Ascii];

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn lines_text(lines: &[Line<'_>]) -> String {
    lines.iter().map(line_text).collect::<Vec<_>>().join("\n")
}

#[test]
fn working_line_keeps_time_and_interrupt_hint_at_mobile_widths() -> Test {
    for color in COLORS {
        for glyph in GLYPHS {
            let theme = Theme::new(color, glyph);
            let mut state = fixture::ready();
            fixture::load(&mut state, vec![fixture::user("msg_u", "check this", 0.0)]);
            update(
                &mut state,
                Msg::Event(Box::new(fixture::event(
                    "started",
                    "session.execution.started",
                    1.0,
                    json!({ "sessionID": "ses_1" }),
                ))),
            );
            state.activity.insert(
                "ses_1".to_string(),
                "reading the parser and its tests before editing".to_string(),
            );

            for width in [24u16, 32, 40, 48, 60] {
                let line =
                    agents::working(&state, 65_000.0, "esc", width, theme).ok_or("working line")?;
                let text = line_text(&line);
                assert!(
                    measured(&line) <= usize::from(width),
                    "{color:?} {glyph:?} w={width}: {text:?}"
                );
                assert!(
                    text.contains("esc interrupt"),
                    "{color:?} {glyph:?} w={width}: {text:?}"
                );
                assert!(
                    text.contains("1m05s"),
                    "{color:?} {glyph:?} w={width}: {text:?}"
                );
                if width >= 32 {
                    assert!(
                        text.contains("rea"),
                        "{color:?} {glyph:?} w={width}: {text:?}"
                    );
                }
                if glyph == GlyphTier::Ascii {
                    assert!(text.is_ascii(), "{color:?} w={width}: {text:?}");
                }
            }

            // Retry notice also clips before the elapsed time and interrupt hint.
            update(
                &mut state,
                Msg::Event(Box::new(fixture::event(
                    "retry",
                    "session.status",
                    65_000.0,
                    json!({
                        "sessionID": "ses_1",
                        "status": {
                            "type": "retry",
                            "attempt": 2,
                            "of": 8,
                            "message": "rate limit exceeded",
                            "wait": 4000
                        }
                    }),
                ))),
            );
            for width in [32u16, 40, 48] {
                let line = agents::working(&state, 65_000.0, "esc", width, theme)
                    .ok_or("retry working line")?;
                let text = line_text(&line);
                assert!(
                    measured(&line) <= usize::from(width),
                    "{color:?} {glyph:?} w={width}: {text:?}"
                );
                assert!(
                    text.contains("esc interrupt") && text.contains("1m05s"),
                    "{color:?} {glyph:?} w={width}: {text:?}"
                );
                assert!(
                    text.contains("retry"),
                    "{color:?} {glyph:?} w={width}: {text:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn composer_borders_and_status_line_never_overflow_at_narrow_widths() -> Test {
    for color in COLORS {
        for glyph in GLYPHS {
            let theme = Theme::new(color, glyph);
            let [top_l, top_r, bot_l, bot_r] = theme.corners();
            let mut home_state = fixture::ready();
            home_state.home_on = true;
            update(
                &mut home_state,
                Msg::LocationLoaded(Box::new(serde_json::from_value(json!({
                    "directory": "/data/data/com.termux/files/home/projects/plasma",
                    "project": {
                        "id": "prj_1",
                        "directory": "/data/data/com.termux/files/home/projects/plasma",
                        "canonical": "/data/data/com.termux/files/home/projects/plasma"
                    }
                }))?)),
            );
            let goal = GoalFooter {
                text: "ship mobile".to_string(),
                state: GoalState::Active,
                reason: None,
                used: 1,
            };
            let status = StatusInput {
                model: Some("anthropic/claude-opus-4-6#high"),
                waiting: 2,
                subagents: 1,
                goal: Some(&goal),
                focused: true,
                ..StatusInput::default()
            };

            for width in [0u16, 1, 2, 4, 6, 11, 12, 16, 20, 28, 32, 40, 48, 60] {
                let rule = layout::rule_line(width, theme);
                assert!(measured(&rule) <= usize::from(width), "rule w={width}");
                let bottom = layout::composer_bottom(width, theme);
                assert!(measured(&bottom) <= usize::from(width), "bottom w={width}");
                let titled = layout::titled_rule("anthropic authorization code", width, theme);
                let titled_s = line_text(&titled);
                assert!(
                    measured(&titled) <= usize::from(width),
                    "titled w={width}: {titled_s:?}"
                );
                if width >= 6 {
                    assert_eq!(measured(&titled), usize::from(width), "{titled_s:?}");
                    assert!(
                        titled_s.starts_with(top_l) && titled_s.ends_with(top_r),
                        "w={width}: {titled_s:?}"
                    );
                }
                if width >= 2 {
                    assert!(
                        line_text(&bottom).starts_with(bot_l)
                            && line_text(&bottom).ends_with(bot_r),
                        "w={width}"
                    );
                }
                let row =
                    layout::composer_row(&Line::from("hello narrow mobile world"), width, theme);
                assert!(measured(&row) <= usize::from(width), "row w={width}");

                if width > 0 {
                    for line in composer::prompt_lines(&home_state, width, theme) {
                        assert!(
                            measured(&line) <= usize::from(width),
                            "prompt w={width}: {:?}",
                            line_text(&line)
                        );
                    }
                }

                let sl = layout::status_line(&status, width, theme);
                let sl_text = line_text(&sl);
                assert!(
                    measured(&sl) <= usize::from(width),
                    "status w={width}: {sl_text:?}"
                );
                if width >= 11 {
                    assert!(
                        sl_text.contains("goal active"),
                        "w={width} goal clipped: {sl_text:?}"
                    );
                    assert!(
                        !sl_text.contains(&format!("{}goal", theme.overflow())),
                        "w={width} overflow glued to goal: {sl_text:?}"
                    );
                }
                if glyph == GlyphTier::Ascii {
                    assert!(titled_s.is_ascii() && sl_text.is_ascii());
                }
            }
        }
    }
    Ok(())
}

#[test]
fn completion_popup_stays_above_composer_at_short_mobile_and_inline_heights() -> Test {
    for glyph in GLYPHS {
        let theme = Theme::new(ColorTier::TrueColor, glyph);
        let mut state = fixture::ready();
        state.composer.set_draft("/");
        let mut popup = composer::popup(&state, 0).ok_or("slash popup")?;
        assert!(popup.items.len() >= 6, "need at least 6 slash commands");
        popup.selected = popup.items.len() - 1;
        let expected_selected = popup.items[popup.selected].label.clone();

        for (width, height) in [(36u16, 6u16), (40, 8), (48, 8), (80, 8), (32, 10), (40, 12)] {
            let prompt =
                composer::prompt_lines(&state, width.saturating_sub(layout::COMPOSER_INSET), theme);
            let view = layout::viewport_layout(
                Rect::new(0, 0, width, height),
                u16::try_from(prompt.len())?,
                0,
                false,
                0,
            );
            let popup_lines =
                composer::popup_lines_in(&popup, width, usize::from(view.rule.y), theme);
            assert!(
                popup_lines.len() <= usize::from(view.rule.y),
                "{width}x{height}: popup taller than space above rule"
            );
            if view.rule.y > 0 {
                assert!(
                    lines_text(&popup_lines).contains(&expected_selected),
                    "{width}x{height}: selected item {expected_selected:?} missing from:\n{}",
                    lines_text(&popup_lines)
                );
            }
            let screen = Screen {
                tail: vec![Line::from("earlier output")],
                popup: popup_lines,
                rule: Some(layout::rule_line(width, theme)),
                prompt,
                status: layout::status_line(
                    &StatusInput {
                        model: Some("openai/gpt-5.4"),
                        focused: true,
                        ..StatusInput::default()
                    },
                    width,
                    theme,
                ),
                ..Screen::default()
            };
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            terminal.draw(|frame| render_screen(frame, &screen, theme))?;
            let buf = terminal.backend().buffer();
            let rows: Vec<String> = (0..height)
                .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
                .collect();

            let prompt_row = rows
                .iter()
                .position(|r| {
                    r.starts_with(theme.vertical()) && r.contains(&format!("{} /", theme.arrow()))
                })
                .ok_or_else(|| {
                    format!(
                        "{width}x{height}: composer prompt erased:\n{}",
                        rows.join("\n")
                    )
                })?;
            let rule_row = rows
                .iter()
                .position(|r| r.starts_with(theme.corners()[0]))
                .ok_or_else(|| {
                    format!(
                        "{width}x{height}: composer border erased:\n{}",
                        rows.join("\n")
                    )
                })?;
            assert!(
                rule_row < prompt_row,
                "{width}x{height}: rule={rule_row} prompt={prompt_row}"
            );
            if view.rule.y > 0 {
                let sel_row = rows
                    .iter()
                    .position(|r| r.contains(&expected_selected))
                    .ok_or_else(|| {
                        format!(
                            "{width}x{height}: selected popup row missing:\n{}",
                            rows.join("\n")
                        )
                    })?;
                assert!(
                    sel_row < rule_row,
                    "{width}x{height}: popup covered composer (sel={sel_row}, rule={rule_row})"
                );
            }
            assert!(
                rows.last().is_some_and(|r| r.contains("gpt-5.4")),
                "{width}x{height}: status row missing:\n{}",
                rows.join("\n")
            );
        }
    }
    Ok(())
}

#[test]
fn overlays_keep_keys_values_and_state_badges_usable_at_mobile_widths_and_short_heights() -> Test {
    for color in COLORS {
        for glyph in GLYPHS {
            let theme = Theme::new(color, glyph);

            // 1. Every overlay footer fits and retains enter + esc at 32-col terminal (inner=28).
            for kind in [
                Overlay::Sessions,
                Overlay::Models,
                Overlay::Agents,
                Overlay::Questions,
                Overlay::Palette,
                Overlay::Help,
                Overlay::Skills,
                Overlay::Mcp,
                Overlay::Form,
                Overlay::Import,
                Overlay::Connect,
                Overlay::Effort,
                Overlay::Settings,
                Overlay::Goal,
            ] {
                for inner in [28u16, 32, 36, 44] {
                    let foot = overlays::footer_for_width(kind, inner, theme);
                    let s = line_text(&foot);
                    assert!(
                        measured(&foot) <= usize::from(inner),
                        "{kind:?} w={inner}: {s:?}"
                    );
                    assert!(s.contains("esc"), "{kind:?} w={inner} dropped esc: {s:?}");
                    if kind != Overlay::Goal {
                        assert!(
                            s.contains("enter"),
                            "{kind:?} w={inner} dropped enter: {s:?}"
                        );
                    }
                    if glyph == GlyphTier::Ascii {
                        assert!(s.is_ascii(), "{kind:?} w={inner}: {s:?}");
                    }
                }
            }

            // 2. /settings keeps labels and active values readable at 32-40 cols (inner=28..36).
            let mut settings_state = fixture::ready();
            update(
                &mut settings_state,
                Msg::PushOverlay {
                    overlay: Overlay::Settings,
                },
            );
            for inner in [28u16, 32, 36] {
                let view = overlays::view_in(&settings_state, 5_000.0, inner, 8, theme)
                    .ok_or("settings view")?;
                let rendered = lines_text(&view.lines);
                for line in &view.lines {
                    assert!(
                        measured(line) <= usize::from(inner),
                        "settings inner={inner}: {:?}",
                        line_text(line)
                    );
                }
                assert!(
                    rendered.contains("fullscreen") && rendered.contains("compact"),
                    "{color:?} {glyph:?} inner={inner} lost active values:\n{rendered}"
                );
                if glyph == GlyphTier::Ascii {
                    assert!(rendered.is_ascii(), "inner={inner}: {rendered:?}");
                }
            }

            // 3. /connect custom choice row keeps the active protocol visible at 32 cols.
            let mut custom_state = fixture::ready();
            custom_state.composer.set_draft("/connect custom");
            update(&mut custom_state, Msg::SubmitPrompt);
            // Move down to the wire field (index 1) and cycle to "anthropic".
            update(&mut custom_state, Msg::OverlayMove { delta: 1 });
            update(&mut custom_state, Msg::FormInsert { value: ' ' });
            update(&mut custom_state, Msg::FormInsert { value: ' ' });
            let custom_view =
                overlays::view_in(&custom_state, 5_000.0, 28, 6, theme).ok_or("custom form")?;
            let custom_text = lines_text(&custom_view.lines);
            assert!(
                custom_text.contains("anthropic"),
                "{color:?} {glyph:?} inner=28 hid active protocol:\n{custom_text}"
            );
            for line in &custom_view.lines {
                assert!(measured(line) <= 28, "{:?}", line_text(line));
            }

            // 4. /help adapts column width so descriptions survive narrow terminals.
            let mut help_state = fixture::ready();
            update(
                &mut help_state,
                Msg::PushOverlay {
                    overlay: Overlay::Help,
                },
            );
            let help_view =
                overlays::view_in(&help_state, 5_000.0, 32, 6, theme).ok_or("help view")?;
            for line in &help_view.lines {
                assert!(measured(line) <= 32, "{:?}", line_text(line));
            }

            // 5. /models preserves state badge with long model IDs and details at 32 cols.
            let mut m_state = fixture::ready();
            let mut m = fixture::model("claude-opus-4-6-extended-context-preview");
            m.name = "anthropic/claude-opus-4-6-extended-context-preview".to_string();
            update(&mut m_state, Msg::ModelsLoaded(vec![m]));
            update(
                &mut m_state,
                Msg::PushOverlay {
                    overlay: Overlay::Models,
                },
            );
            let m_view = overlays::view_in(&m_state, 5_000.0, 28, 4, theme).ok_or("models view")?;
            let m_text = lines_text(&m_view.lines);
            assert!(
                m_text.contains("idle") || m_text.contains("ready") || m_text.contains("running"),
                "inner=28 dropped model state badge:\n{m_text}"
            );
            for line in &m_view.lines {
                assert!(measured(line) <= 28, "{:?}", line_text(line));
            }

            // 6. /questions preserves waiting badge with long titles at 32 cols (inner=28).
            let mut q_state = fixture::ready();
            let q: plasma_protocol::FormInfo = serde_json::from_value(json!({
                "id": "q_long",
                "sessionID": "ses_1",
                "title": "Question",
                "metadata": {
                    "kind": "question", "blocking": true, "asked": 1_000.0, "status": "open",
                    "sessionTitle": "Long session", "agent": "explore"
                },
                "fields": [{
                    "type": "string", "key": "q0",
                    "title": "Should we migrate the production database cluster tonight or wait for Monday?",
                    "required": true, "custom": true,
                    "options": [{ "value": "now", "label": "now" }]
                }]
            }))?;
            update(&mut q_state, Msg::QuestionsLoaded(vec![q]));
            update(
                &mut q_state,
                Msg::PushOverlay {
                    overlay: Overlay::Questions,
                },
            );
            let q_view =
                overlays::view_in(&q_state, 60_000.0, 28, 4, theme).ok_or("questions view")?;
            let q_text = lines_text(&q_view.lines);
            assert!(
                q_text.contains("waiting"),
                "inner=28 dropped waiting badge:\n{q_text}"
            );
            for line in &q_view.lines {
                assert!(measured(line) <= 28, "{:?}", line_text(line));
            }

            // 6. /goal scrolls through all wrapped lines in a short 3-row viewport.
            let mut goal_state = fixture::ready();
            goal_state.sessions.set_metadata(
                "ses_1",
                json!({
                    "goal": {
                        "text": "audit every single TUI layout surface across narrow mobile widths and short heights until everything fits cleanly and reaches the final sentinel word ENDGOAL",
                        "status": "paused",
                        "reason": "waiting on final device check",
                        "used": 4
                    }
                }),
            );
            goal_state.composer.set_draft("/goal");
            update(&mut goal_state, Msg::SubmitPrompt);
            for _ in 0..20 {
                update(&mut goal_state, Msg::OverlayMove { delta: 1 });
            }
            let goal_view =
                overlays::view_in(&goal_state, 5_000.0, 28, 3, theme).ok_or("goal view")?;
            let goal_text = lines_text(&goal_view.lines);
            assert_eq!(goal_view.lines.len(), 3);
            assert!(
                goal_text.contains("device check"),
                "short /goal failed to scroll to bottom:\n{goal_text}"
            );
            for line in &goal_view.lines {
                assert!(measured(line) <= 28, "{:?}", line_text(line));
            }
        }
    }
    Ok(())
}

#[test]
fn permission_and_multitab_form_stay_actionable_at_short_heights_and_narrow_widths() -> Test {
    for color in COLORS {
        for glyph in GLYPHS {
            let theme = Theme::new(color, glyph);
            let scope = ["ses_1".to_string()];

            // Long wrapped shell command in a permission request across short heights 2..=6.
            let mut requests = plasma_tui_core::Requests::default();
            requests.queue_permission(fixture::permission(
                "per_long",
                "shell",
                "cargo test --workspace --all-targets -- --nocapture && git status --short --branch && echo done_tail",
            ));
            for width in [28u16, 32, 36] {
                for rows in 2usize..=6 {
                    let zone = overlays::request_zone_in(&requests, &scope, width, rows, theme);
                    let rendered = lines_text(&zone);
                    assert!(zone.len() <= rows, "w={width} r={rows}:\n{rendered}");
                    for line in &zone {
                        assert!(
                            measured(line) <= usize::from(width),
                            "w={width} r={rows}: {:?}",
                            line_text(line)
                        );
                    }
                    assert!(
                        rendered.contains("shell"),
                        "w={width} r={rows} lost header:\n{rendered}"
                    );
                    if rows >= 4 {
                        assert!(
                            rendered.contains("1 allow once")
                                && rendered.contains("2 allow always")
                                && rendered.contains("3 reject"),
                            "w={width} r={rows} hid permission choices:\n{rendered}"
                        );
                    } else {
                        assert!(
                            rendered.contains("1 once")
                                && rendered.contains("2 always")
                                && rendered.contains("3 reject"),
                            "w={width} r={rows} hid compact choices:\n{rendered}"
                        );
                    }
                }
            }

            // Multi-tab form focused on the last tab keeps active tab & enter/esc hints at 28-36 cols.
            let mut form_reqs = plasma_tui_core::Requests::default();
            form_reqs.queue_form(serde_json::from_value(json!({
                "id": "frm_tabs",
                "sessionID": "ses_1",
                "title": "Release",
                "fields": [
                    { "type": "string", "key": "f0", "title": "Database", "description": "Pick DB?" },
                    { "type": "string", "key": "f1", "title": "Migration", "description": "Run migration?" },
                    { "type": "string", "key": "f2", "title": "Telemetry", "description": "Enable metrics?" },
                    {
                        "type": "multiselect",
                        "key": "f3",
                        "title": "Confirm",
                        "description": "Select targets to deploy?",
                        "options": [
                            { "value": "prod", "label": "Production" },
                            { "value": "stage", "label": "Staging" }
                        ]
                    }
                ]
            }))?);
            form_reqs.focus_form("frm_tabs", 3);
            for width in [28u16, 32, 36] {
                let zone = overlays::request_zone_in(&form_reqs, &scope, width, 10, theme);
                let rendered = lines_text(&zone);
                for line in &zone {
                    assert!(
                        measured(line) <= usize::from(width),
                        "form w={width}: {:?}",
                        line_text(line)
                    );
                }
                assert!(
                    rendered.contains("4/4") && rendered.contains("Confirm"),
                    "w={width} clipped focused tab:\n{rendered}"
                );
                assert!(
                    rendered.contains("enter submit") && rendered.contains("esc dismiss"),
                    "w={width} clipped form hints:\n{rendered}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn welcome_banner_adapts_to_short_heights_without_slicing_orb() {
    for color in COLORS {
        for glyph in GLYPHS {
            let theme = Theme::new(color, glyph);
            let mut state = fixture::ready();
            state.location.config.model = Some("anthropic/claude-opus-4-6#high".to_string());
            state.location.branch = Some("mobile-tui".to_string());

            for width in [32u16, 40, 60, 80] {
                for max_height in [1u16, 3, 4, 6, 7, 12] {
                    let lines =
                        home::welcome_lines_in(&state, "0.2.0", 1_000.0, width, max_height, theme);
                    assert!(
                        lines.len() <= usize::from(max_height),
                        "{width}x{max_height}: got {} rows",
                        lines.len()
                    );
                    for line in &lines {
                        assert!(
                            measured(line) <= usize::from(width),
                            "{width}x{max_height}: {:?}",
                            line_text(line)
                        );
                    }
                    let rendered = lines_text(&lines);
                    assert!(
                        rendered.contains("plasma"),
                        "{width}x{max_height} missing wordmark:\n{rendered}"
                    );
                    if width >= 60 && max_height == 6 {
                        assert_eq!(
                            lines.len(),
                            4,
                            "60x6 should use intact 4-row mini orb instead of slicing 7-row orb"
                        );
                    }
                    if glyph == GlyphTier::Ascii {
                        assert!(rendered.is_ascii(), "{width}x{max_height}: {rendered:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn termux_skips_kitty_keyboard_probe_locally_but_allows_ssh_clients() {
    let check = |pairs: &[(&str, &str)]| {
        let map: HashMap<&str, &str> = pairs.iter().copied().collect();
        terminal::should_probe_keyboard(&|key| map.get(key).map(|value| (*value).to_string()))
    };

    assert!(!check(&[
        ("TERMUX_VERSION", "0.118.1"),
        ("TERM", "xterm-256color"),
    ]));
    assert!(check(&[
        ("TERMUX_VERSION", "0.118.1"),
        ("SSH_TTY", "/dev/pts/1"),
        ("TERM", "xterm-ghostty"),
        ("TERM_PROGRAM", "ghostty"),
    ]));
}
