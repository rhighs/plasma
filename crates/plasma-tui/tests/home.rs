//! The home: its layout at three sizes, empty and busy, in every colour and
//! glyph tier, and the keys that move its selection.

use plasma_tui::composer::prompt_lines;
use plasma_tui::home;
use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState};
use plasma_tui::layout;
use plasma_tui::runtime::{Screen, key_context, render_screen};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::{AppState, ConnectionStatus, Msg, SystemStats, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::text::Line;
use serde_json::json;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const VERSION: &str = "0.0.0";
const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];
const GLYPHS: [GlyphTier; 2] = [GlyphTier::Blocks, GlyphTier::Ascii];
const SIZES: [(u16, u16); 3] = [(80, 24), (120, 40), (60, 16)];

fn text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn session(
    id: &str,
    title: &str,
    updated: f64,
    dir: &str,
) -> Result<plasma_protocol::SessionInfo, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": id, "projectID": "proj_1", "cost": 0.0,
        "tokens": { "input": 0.0, "output": 0.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
        "time": { "created": updated, "updated": updated },
        "title": title, "location": { "directory": dir },
    }))?)
}

fn ms(at: f64) -> i64 {
    at as i64
}

fn connected() -> Result<AppState, Box<dyn Error>> {
    let mut state = AppState {
        home_on: true,
        ..AppState::default()
    };
    update(
        &mut state,
        Msg::Connection {
            status: ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    update(&mut state, Msg::Tick { now: 100_000_000.0 });
    update(
        &mut state,
        Msg::LocationLoaded(Box::new(serde_json::from_value(json!({
            "directory": "/work/plasma",
            "project": { "id": "prj_1", "directory": "/work/plasma", "canonical": "/work/plasma" }
        }))?)),
    );
    state.location.config.model = Some("anthropic/claude-opus-4#high".to_string());
    state.system_stats = Some((
        "/work/plasma".to_string(),
        SystemStats {
            cpu_percent: Some(12),
            memory_percent: Some(61),
            disk_available: Some(120 << 30),
        },
        100_000_000.0,
    ));
    Ok(state)
}

fn busy() -> Result<AppState, Box<dyn Error>> {
    let mut state = connected()?;
    let now = 100_000_000.0;
    let mut infos = Vec::new();
    for i in 0..6 {
        infos.push(session(
            &format!("run_{i}"),
            &format!("running session number {i}"),
            now - 60_000.0 * f64::from(i),
            "/work/plasma",
        )?);
    }
    for i in 0..12 {
        let dir = if i % 3 == 0 {
            "/work/other"
        } else {
            "/work/plasma"
        };
        infos.push(session(
            &format!("old_{i}"),
            &format!("older session {i}"),
            now - 3_600_000.0 * f64::from(i + 1),
            dir,
        )?);
    }
    update(&mut state, Msg::SessionsLoaded(infos));
    let generation = state.active_fetch;
    update(
        &mut state,
        Msg::ActiveLoaded {
            sessions: (0..6).map(|i| format!("run_{i}")).collect(),
            generation,
        },
    );
    let tasks = (0..5)
        .map(|i| {
            serde_json::from_value(json!({
                "id": format!("tsk_{i}"), "title": format!("subagent {i}"), "parentID": "run_0",
                "sessionID": format!("kid_{i}"), "status": "running",
                "time": { "created": now - 90_000.0, "updated": now - 1_000.0 * f64::from(i), "started": now - 90_000.0 }
            }))
        })
        .collect::<Result<Vec<plasma_protocol::TaskInfo>, _>>()?;
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "run_0".to_string(),
            tasks,
        },
    );
    update(
        &mut state,
        Msg::WorkflowRecentLoaded(vec![serde_json::from_value(json!({
            "id": "wfr_1", "sessionID": "run_0", "workflow": "superflow",
            "source": "project", "status": "running",
            "time": { "created": now - 200_000.0, "updated": now }
        }))?]),
    );
    update(
        &mut state,
        Msg::StemsLoaded(serde_json::from_value(json!([
            { "name": "nightly", "enabled": true, "dir": "/w", "file": "/h/n.md",
              "last": { "sessionID": "t", "started": ms(now - 40_000.0), "trigger": "schedule", "status": "running", "running": true } },
            { "name": "tidy", "enabled": true, "schedule": "0 3 * * *", "next": ms(now + 4_000_000.0), "dir": "/w", "file": "/h/t.md",
              "last": { "sessionID": "s", "started": ms(now - 80_000_000.0), "trigger": "schedule", "status": "stop" } },
            { "name": "audit", "enabled": true, "schedule": "0 9 * * 1", "next": ms(now + 90_000_000.0), "dir": "/w", "file": "/h/a.md",
              "last": { "sessionID": "u", "started": ms(now - 90_000_000.0), "trigger": "schedule", "status": "error" } },
            { "name": "weekly", "enabled": false, "dir": "/w", "file": "/h/w.md" },
            { "name": "sweep", "enabled": true, "dir": "/w", "file": "/h/s.md" }
        ]))?),
    );
    state
        .requests
        .queue_permission(plasma_protocol::PermissionRequest {
            id: "perm_1".into(),
            session_id: "run_1".into(),
            action: "bash".into(),
            resources: vec!["ls".into()],
            save: Vec::new(),
            metadata: None,
            message: None,
        });
    Ok(state)
}

fn screen(state: &AppState, width: u16, height: u16, theme: Theme) -> Screen {
    let prompt = prompt_lines(state, width.saturating_sub(layout::COMPOSER_INSET), theme);
    let area = Rect::new(0, 0, width, height);
    let view = layout::viewport_layout(area, u16::try_from(prompt.len()).unwrap_or(1), 0, false, 0);
    Screen {
        tail: home::lines(state, VERSION, width, view.tail.height, theme),
        rule: Some(layout::rule_line(width, theme)),
        prompt,
        status: Line::from("status"),
        ..Screen::default()
    }
}

fn draw(
    state: &AppState,
    width: u16,
    height: u16,
    theme: Theme,
) -> Result<Vec<String>, Box<dyn Error>> {
    let screen = screen(state, width, height, theme);
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
    let buf = terminal.backend().buffer().clone();
    Ok((0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect())
}

fn plain() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
}

#[test]
fn the_empty_home_says_so_in_every_panel_at_every_size() -> Test {
    let state = connected()?;
    for (w, h) in SIZES {
        let rows = draw(&state, w, h, plain())?;
        assert_eq!(rows.len(), usize::from(h));
        let all = rows.join("\n");
        for fact in [
            "plasma 0.0.0",
            "claude-opus-4#high",
            "/work/plasma",
            "disk 120G free",
            "RAM 61%",
            "nothing running",
            "no sessions yet",
            "no stems",
            "enter start a session",
        ] {
            if (w, h) == (60, 16) && matches!(fact, "no stems" | "RAM 61%") {
                continue;
            }
            assert!(all.contains(fact), "{w}x{h}: {fact}\n{all}");
        }
        let composer = rows
            .iter()
            .position(|r| {
                r.contains("start a new session in /work/plasma")
                    || r.contains("start a new session in")
            })
            .ok_or("the composer placeholder")?;
        assert!(
            composer + 2 >= usize::from(h) - 1,
            "{w}x{h}: the composer sits at the bottom\n{all}"
        );
    }
    Ok(())
}

#[test]
fn a_fresh_launch_shows_no_home_panels() -> Test {
    let mut state = connected()?;
    state.home_on = false;
    assert!(!state.home_visible());
    let all = draw(&state, 120, 30, plain())?.join("\n");
    for fact in [
        "nothing running",
        "no sessions yet",
        "no stems",
        "disk 120G free",
    ] {
        assert!(!all.contains(fact), "{fact}\n{all}");
    }
    assert!(!text(&prompt_lines(&state, 76, plain())[0]).contains("start a new session"));
    let ctx = key_context(&state, false, plasma_tui::keys::WorkflowInput::None);
    assert!(!ctx.home && !ctx.home_shown);
    Ok(())
}

#[test]
fn the_placeholder_names_the_directory_and_gives_way_to_typing() -> Test {
    let mut state = connected()?;
    let theme = plain();
    let empty = prompt_lines(&state, 76, theme);
    assert!(text(&empty[0]).contains("start a new session in /work/plasma"));
    state.composer.editor_mut().insert_char('x');
    let typed = prompt_lines(&state, 76, theme);
    assert!(!text(&typed[0]).contains("start a new session"));
    Ok(())
}

#[test]
fn the_busy_home_lists_every_panel_in_one_row_format() -> Test {
    let state = busy()?;
    let theme = plain();
    let rows = draw(&state, 120, 40, theme)?;
    let all = rows.join("\n");
    let sep = theme.separator();
    for fact in [
        format!("running session number 1 {sep} needs you"),
        "running session number 0".to_string(),
        "task subagent".to_string(),
        "flow superflow".to_string(),
        "stem nightly".to_string(),
        "older session 1".to_string(),
        "tidy".to_string(),
    ] {
        assert!(all.contains(&fact), "{fact}\n{all}");
    }
    assert!(
        all.contains("+1 more"),
        "the fifth session is capped: {all}"
    );
    let title = rows
        .iter()
        .position(|r| r.contains("now"))
        .ok_or("now title")?;
    assert!(
        rows[title].contains("recent"),
        "two columns at 120: now beside recent\n{all}"
    );
    Ok(())
}

#[test]
fn below_a_hundred_columns_the_panels_stack_by_priority() -> Test {
    let state = busy()?;
    let rows = draw(&state, 80, 40, plain())?;
    let at = |name: &str| rows.iter().position(|r| r.trim_start().starts_with(name));
    let (now, recent, stems) = (at("now"), at("recent"), at("stems"));
    assert!(
        now.is_some() && recent.is_some() && stems.is_some(),
        "{}",
        rows.join("\n")
    );
    assert!(now < recent && recent < stems);
    Ok(())
}

#[test]
fn a_short_view_trims_rows_before_the_composer_and_says_how_many() -> Test {
    let state = busy()?;
    let rows = draw(&state, 60, 16, plain())?;
    let all = rows.join("\n");
    assert_eq!(rows.len(), 16);
    assert!(all.contains("plasma 0.0.0"), "{all}");
    assert!(all.contains("more"), "{all}");
    assert!(
        rows[13].contains(plain().cursor()) || rows[13].contains("start a new session"),
        "{all}"
    );
    assert!(
        rows[12].starts_with(plain().corners()[0]) || rows[12].contains(plain().rule(3).as_str()),
        "{all}"
    );
    for (w, h) in [(60, 10), (80, 8), (40, 6)] {
        let rows = draw(&state, w, h, plain())?;
        assert_eq!(rows.len(), usize::from(h));
        assert!(
            rows[usize::from(h) - 2].contains("start a new session")
                || rows[usize::from(h) - 3].contains("start a new session")
        );
    }
    Ok(())
}

#[test]
fn a_selected_row_carries_the_pointer_and_the_selected_role() -> Test {
    let mut state = busy()?;
    update(&mut state, Msg::HomeMove { delta: 1 });
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs);
            let lines = home::lines(&state, VERSION, 120, 30, theme);
            let row = lines
                .iter()
                .find(|l| text(l).contains(&format!("{} running session number 1", theme.arrow())))
                .ok_or("the selected row")?;
            let name = row
                .spans
                .iter()
                .find(|s| s.content.contains("running session number 1"))
                .ok_or("name span")?;
            assert_eq!(
                name.style.fg,
                theme.style(TextRole::Selected).fg,
                "{tier:?} {glyphs:?}"
            );
            let hint = lines.last().map(text).ok_or("hint")?;
            assert!(
                hint.contains("enter open") && hint.contains("esc back to the prompt"),
                "{hint}"
            );
        }
    }
    Ok(())
}

#[test]
fn every_tier_keeps_one_layout_and_the_ascii_tier_stays_ascii() -> Test {
    for state in [connected()?, busy()?] {
        for (w, h) in SIZES {
            for glyphs in GLYPHS {
                let base: Vec<String> = home::lines(
                    &state,
                    VERSION,
                    w,
                    h - 4,
                    Theme::new(ColorTier::TrueColor, glyphs),
                )
                .iter()
                .map(text)
                .collect();
                for tier in TIERS {
                    let theme = Theme::new(tier, glyphs);
                    let lines = home::lines(&state, VERSION, w, h - 4, theme);
                    let rows: Vec<String> = lines.iter().map(text).collect();
                    assert_eq!(
                        rows, base,
                        "{tier:?} {glyphs:?} {w}x{h}: tiers change paint, not layout"
                    );
                    assert!(rows.len() <= usize::from(h - 4));
                    for row in &rows {
                        assert!(layout::measure(row) <= usize::from(w), "{w}x{h}: {row}");
                        if glyphs == GlyphTier::Ascii {
                            assert!(row.is_ascii(), "{tier:?} {w}x{h}: {row}");
                        }
                    }
                    if tier == ColorTier::Mono {
                        assert!(
                            lines
                                .iter()
                                .flat_map(|l| &l.spans)
                                .all(|s| s.style.fg.is_none()),
                            "NO_COLOR paints no foreground"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn state_carries_the_colour_and_a_low_resource_the_warning_role() -> Test {
    let mut state = busy()?;
    state.resources = vec!["disk low: 3.1 GiB free".to_string()];
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let lines = home::lines(&state, VERSION, 120, 36, theme);
    let span = |needle: &str| {
        lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.content.contains(needle))
            .map(|s| s.style)
    };
    assert_eq!(
        span("disk low: 3.1 GiB free"),
        Some(theme.style(TextRole::Warning))
    );
    assert!(
        span("disk 120G").is_none(),
        "the low disk replaces the reading"
    );
    assert_eq!(span("needs you"), Some(theme.style(TextRole::Waiting)));
    assert_eq!(span("working"), Some(theme.style(TextRole::Running)));
    Ok(())
}

fn press(code: KeyCode, ctx: &KeyContext) -> Option<Action> {
    KeyState::default().dispatch(
        KeyEvent::new(code, KeyModifiers::NONE),
        &KeyMap::default(),
        ctx,
    )
}

#[test]
fn tab_and_the_arrows_move_the_selection_only_on_an_empty_draft_with_rows() -> Test {
    let state = busy()?;
    let ctx = key_context(&state, false, plasma_tui::keys::WorkflowInput::None);
    assert!(ctx.home && !ctx.home_selected);
    assert_eq!(press(KeyCode::Tab, &ctx), Some(Action::HomeMove(1)));
    assert_eq!(press(KeyCode::Down, &ctx), Some(Action::HomeMove(1)));
    assert_eq!(press(KeyCode::Up, &ctx), Some(Action::HomeMove(-1)));
    assert_eq!(press(KeyCode::BackTab, &ctx), Some(Action::HomeMove(-1)));
    assert_eq!(
        press(KeyCode::Enter, &ctx),
        Some(Action::OpenChild),
        "enter without a selection is the old enter"
    );
    assert_eq!(press(KeyCode::Esc, &ctx), Some(Action::HomeClear));

    let mut picked = state.clone();
    update(&mut picked, Msg::HomeMove { delta: 1 });
    let ctx = key_context(&picked, false, plasma_tui::keys::WorkflowInput::None);
    assert_eq!(press(KeyCode::Enter, &ctx), Some(Action::HomeOpen));
    assert_eq!(press(KeyCode::Esc, &ctx), Some(Action::HomeClear));

    let mut typed = state.clone();
    typed.composer.editor_mut().insert_char('a');
    let ctx = key_context(&typed, false, plasma_tui::keys::WorkflowInput::None);
    assert!(!ctx.home);
    assert_eq!(press(KeyCode::Tab, &ctx), Some(Action::Insert('\t')));
    assert_eq!(press(KeyCode::Up, &ctx), Some(Action::Up));
    Ok(())
}

#[test]
fn any_character_goes_to_the_composer_even_with_a_selection() -> Test {
    let mut state = busy()?;
    update(&mut state, Msg::HomeMove { delta: 1 });
    let ctx = key_context(&state, false, plasma_tui::keys::WorkflowInput::None);
    for c in ['a', 'x', 'j', '/', ' '] {
        assert_eq!(
            press(KeyCode::Char(c), &ctx),
            Some(Action::Insert(c)),
            "{c}"
        );
    }
    Ok(())
}

#[test]
fn the_home_gives_the_keys_back_in_a_session_and_while_an_overlay_is_open() -> Test {
    let mut state = busy()?;
    let overlay = {
        update(
            &mut state,
            Msg::PushOverlay {
                overlay: plasma_tui_core::Overlay::Help,
            },
        );
        key_context(&state, false, plasma_tui::keys::WorkflowInput::None)
    };
    assert!(!overlay.home);
    let mut open = busy()?;
    update(
        &mut open,
        Msg::SelectSession {
            session_id: "run_0".into(),
        },
    );
    assert!(!key_context(&open, false, plasma_tui::keys::WorkflowInput::None).home);
    Ok(())
}
