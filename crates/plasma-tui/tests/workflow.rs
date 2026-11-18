//! Workflow rendering: the two-pane and stacked layouts, agent cards, the
//! footer, the live line, the list, the save dialog and the launch dialog.

mod common;

use common::ready;

type Test = Result<(), Box<dyn std::error::Error>>;
use plasma_tui::keys::{Action, Chord, KeyContext, KeyMap, KeyState, WorkflowInput};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::workflow::{line, list, progress, save};
use plasma_tui_core::{
    AppState, ApprovalDialog, LargeRunThresholds, Msg, Overlay, SaveDialog, SaveScope,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use serde_json::json;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn workflow_state() -> Result<AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    plasma_tui_core::update(
        &mut state,
        Msg::LocationLoaded(Box::new(serde_json::from_value(json!({
            "directory": "/work/proj",
            "project": { "id": "proj_1", "directory": "/work/proj", "canonical": "/work/proj" }
        }))?)),
    );
    for event in [
        json!({ "id": "evt_run", "type": "workflow.run.updated", "created": 1000.0, "data": { "run": { "id": "wfr_1", "sessionID": "ses_1", "workflow": "review", "source": "project", "status": "running", "currentStep": "step_b1", "projection": { "agents": 4, "tokens": 1000, "projectedTokens": 200000 }, "time": { "created": 1000.0, "updated": 3000.0 } }} }),
        json!({ "id": "evt_phase_a", "type": "workflow.step.updated", "created": 1000.0, "data": { "step": { "runID": "wfr_1", "id": "phase#1", "kind": "phase", "title": "Plan", "state": "completed", "attempt": 1, "time": { "created": 1000.0, "updated": 1500.0, "started": 1000.0, "completed": 1500.0 } }} }),
        json!({ "id": "evt_phase_b", "type": "workflow.step.updated", "created": 1500.0, "data": { "step": { "runID": "wfr_1", "id": "phase#2", "kind": "phase", "title": "Build the workflow parity surface today now", "state": "running", "attempt": 1, "time": { "created": 1000.0, "updated": 1500.0, "started": 1500.0 } }} }),
        json!({ "id": "evt_phase_c", "type": "workflow.step.updated", "created": 1000.0, "data": { "step": { "runID": "wfr_1", "id": "phase#3", "kind": "phase", "title": "Verify", "state": "pending", "attempt": 1, "time": { "created": 1000.0, "updated": 1000.0 } }} }),
        json!({ "id": "evt_step_a", "type": "workflow.step.updated", "created": 1100.0, "data": { "step": { "runID": "wfr_1", "id": "step_a1", "kind": "task", "title": "Survey", "state": "completed", "attempt": 1, "taskID": "tsk_a1", "input": { "prompt": "Survey the tree" }, "time": { "created": 1000.0, "updated": 1400.0, "started": 1100.0, "completed": 1400.0 } }} }),
        json!({ "id": "evt_step_b1", "type": "workflow.step.updated", "created": 1600.0, "data": { "step": { "runID": "wfr_1", "id": "step_b1", "kind": "task", "title": "Implement", "state": "running", "attempt": 2, "taskID": "tsk_b1", "input": { "prompt": "Implement the workflow surface" }, "time": { "created": 1000.0, "updated": 3000.0, "started": 1600.0 } }} }),
        json!({ "id": "evt_step_b2", "type": "workflow.step.updated", "created": 1600.0, "data": { "step": { "runID": "wfr_1", "id": "step_b2", "kind": "task", "title": "Test", "state": "running", "attempt": 1, "taskID": "tsk_b2", "time": { "created": 1000.0, "updated": 2900.0, "started": 1600.0 } }} }),
        json!({ "id": "evt_task_b1", "type": "task.updated", "created": 3000.0, "data": { "task": { "id": "tsk_b1", "title": "Implement", "parentID": "ses_1", "sessionID": "ses_child", "status": "waiting", "dependencies": [], "background": true, "agent": "build", "workflow": { "runID": "wfr_1", "stepID": "step_b1" }, "attempt": 2, "stalled": true, "usage": { "cost": 0.5, "tokens": { "input": 700, "output": 300, "reasoning": 0, "cache": { "read": 0, "write": 0 } } }, "time": { "created": 1600.0, "updated": 3000.0, "started": 1600.0 } }} }),
        json!({ "id": "evt_task_b2", "type": "task.updated", "created": 2900.0, "data": { "task": { "id": "tsk_b2", "title": "Test", "parentID": "ses_1", "sessionID": "ses_child2", "status": "running", "dependencies": [], "background": true, "agent": "verify", "workflow": { "runID": "wfr_1", "stepID": "step_b2" }, "attempt": 1, "time": { "created": 1600.0, "updated": 2900.0, "started": 1600.0 } }} }),
        json!({ "id": "evt_child_task", "type": "task.updated", "created": 2800.0, "data": { "task": { "id": "tsk_child", "title": "write tests", "parentID": "ses_child", "sessionID": "ses_nested", "status": "completed", "dependencies": [], "background": true, "agent": "verify", "time": { "created": 2000.0, "updated": 2800.0, "started": 2000.0, "completed": 2800.0 } }} }),
    ] {
        let event = serde_json::from_value(event)?;
        plasma_tui_core::update(&mut state, Msg::Event(Box::new(event)));
    }
    plasma_tui_core::update(
        &mut state,
        Msg::WorkflowDefinitionsLoaded {
            session_id: "ses_1".to_string(),
            definitions: vec![serde_json::from_value(json!({
                "name": "ship",
                "description": "Ship the parity surface",
                "phases": [{ "title": "Plan" }, { "title": "Ship" }],
                "source": "project",
                "path": ".plasma/workflows/ship.ts"
            }))?],
        },
    );
    Ok(state)
}

fn snapshot(lines: &[Line<'static>], width: u16) -> Result<String, Box<dyn std::error::Error>> {
    let height = u16::try_from(lines.len())?.max(1);
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|frame| {
        frame.render_widget(Paragraph::new(lines.to_vec()), frame.area());
    })?;
    let buffer = terminal.backend().buffer();
    let rows: Vec<String> = (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    Ok(rows.join("\n"))
}

/// Body rows the tests give the workflow view.
const ROWS: usize = 30;

fn view_text(
    state: &AppState,
    width: u16,
    rows: usize,
) -> Result<String, Box<dyn std::error::Error>> {
    let view = plasma_tui::workflow::overlay(state, width, rows, theme()).ok_or("no overlay")?;
    let mut lines = view.lines.clone();
    lines.extend(view.footer);
    snapshot(&lines, width)
}

fn apply(state: &mut AppState, events: Vec<serde_json::Value>) -> Test {
    for event in events {
        plasma_tui_core::update(state, Msg::Event(Box::new(serde_json::from_value(event)?)));
    }
    Ok(())
}

/// A run 14m26s in with 24 of 27 agents done and the Review phase selected
/// with the pointer on its sixteenth agent. Review agents 17 to 19 still run;
/// agent 17 has been idle for 2m10s.
fn screenshot_state() -> Result<AppState, Box<dyn std::error::Error>> {
    const NOW: f64 = 866_000.0;
    let mut state = ready();
    plasma_tui_core::update(&mut state, Msg::Tick { now: NOW });
    let mut events = vec![json!({
        "id": "evt_run", "type": "workflow.run.updated", "created": 0.0,
        "data": { "run": {
            "id": "wfr_sf", "sessionID": "ses_1", "workflow": "sf-assemble-conductor",
            "source": "dynamic", "status": "running",
            "description": "sf:assemble conductor: squads plan, build, cross-review, verify and merge their cards",
            "time": { "created": 0.0, "updated": NOW }
        }}
    })];
    let phases = [
        "Plan",
        "Build",
        "Review",
        "Verify",
        "Merge",
        "Acceptance",
        "Ship",
    ];
    for (index, title) in phases.iter().enumerate() {
        events.push(json!({
            "id": format!("evt_phase_{index}"), "type": "workflow.step.updated", "created": 0.0,
            "data": { "step": {
                "runID": "wfr_sf", "id": format!("phase#{}", index + 1), "kind": "phase",
                "title": title, "state": "pending", "attempt": 1,
                "time": { "created": 0.0, "updated": 0.0 }
            }}
        }));
    }
    let agents = [
        ("Plan", 3),
        ("Build", 2),
        ("Review", 20),
        ("Verify", 1),
        ("Merge", 1),
    ]
    .into_iter()
    .flat_map(|(phase, n)| (0..n).map(move |i| (phase, i)));
    for (index, (phase, i)) in agents.enumerate() {
        let label = format!("{}:{i}", phase.to_uppercase());
        let running = phase == "Review" && i >= 17;
        let (state, started, ended) = if running {
            ("running", NOW - 164_000.0, None)
        } else {
            ("completed", 100_000.0, Some(329_000.0))
        };
        let progress = (running && i == 17).then_some(NOW - 130_000.0);
        let updated = ended.unwrap_or(started);
        events.push(json!({
            "id": format!("evt_step_{index}"), "type": "workflow.step.updated", "created": updated,
            "data": { "step": {
                "runID": "wfr_sf", "id": format!("a{index}"), "kind": "task", "title": label,
                "state": state, "attempt": 1, "index": index, "phase": phase,
                "model": "anthropic/claude-opus-5-5", "taskID": format!("tsk_{index}"),
                "lastProgressAt": progress,
                "input": { "prompt": format!("Review {label}") },
                "result": if running { json!(null) } else { json!({ "text": format!("{label} done") }) },
                "time": { "created": 0.0, "updated": updated, "started": started, "completed": ended }
            }}
        }));
        events.push(json!({
            "id": format!("evt_task_{index}"), "type": "task.updated", "created": updated,
            "data": { "task": {
                "id": format!("tsk_{index}"), "title": label, "parentID": "ses_1",
                "sessionID": format!("ses_a{index}"), "status": state, "dependencies": [],
                "background": true,
                "workflow": { "runID": "wfr_sf", "stepID": format!("a{index}") },
                "usage": { "cost": 0.0, "tokens": { "input": 94_200, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } } },
                "time": { "created": 0.0, "updated": updated, "started": started, "completed": ended }
            }}
        }));
    }
    apply(&mut state, events)?;
    plasma_tui_core::update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_sf".to_string(),
        },
    );
    plasma_tui_core::update(&mut state, Msg::WorkflowMove { delta: 2 });
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    plasma_tui_core::update(&mut state, Msg::WorkflowMove { delta: 15 });
    Ok(state)
}

#[test]
fn the_view_shows_two_panes_at_120_columns_and_stacks_them_at_60() -> Test {
    let state = screenshot_state()?;
    let wide = view_text(&state, 120, ROWS)?;
    assert!(
        wide.lines()
            .all(|row| plasma_tui::layout::measure(row) <= 120)
    );
    assert!(wide.contains("24/27 agents · 14m26s"), "{wide}");
    assert!(wide.contains("╭ phases"), "{wide}");
    assert!(wide.contains("Review · 20 agents"), "{wide}");
    assert!(wide.contains("❯✔ REVIEW:15"), "{wide}");
    assert!(wide.contains("idle 2m 10s"), "{wide}");

    let narrow = view_text(&state, 60, 24)?;
    assert!(
        narrow
            .lines()
            .all(|row| plasma_tui::layout::measure(row) <= 60)
    );
    assert!(!narrow.contains("╭ phases"), "{narrow}");
    assert!(
        narrow.lines().any(|row| row.starts_with("❯ 3 Review")),
        "{narrow}"
    );
    assert!(narrow.contains("❯ ✔ REVIEW:15"), "{narrow}");
    assert!(narrow.contains("of 20 ↓"), "{narrow}");
    Ok(())
}

#[test]
fn the_selection_takes_its_own_colour_and_states_keep_theirs() -> Test {
    let state = screenshot_state()?;
    let view = plasma_tui::workflow::overlay(&state, 120, ROWS, theme()).ok_or("no overlay")?;
    let selected = theme().style(TextRole::Selected).fg;
    let find = |needle: &str| {
        view.lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .find(|span| span.content.trim_end() == needle)
            .map(|span| span.style.fg)
    };
    assert_eq!(find("Review"), Some(selected), "the selected phase");
    assert_eq!(
        find("Plan"),
        Some(None),
        "an unselected phase keeps the body text"
    );
    assert_eq!(find("REVIEW:15"), Some(selected), "the selected agent");
    assert_eq!(find("✔"), Some(theme().style(TextRole::Done).fg));
    Ok(())
}

#[test]
fn an_agent_card_shows_its_status_prompt_and_outcome_and_filters_apply() -> Test {
    let mut state = screenshot_state()?;
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    let text = view_text(&state, 120, ROWS)?;
    for needle in [
        "✔ completed · Opus 5.5",
        "Review REVIEW:15",
        "no tool calls.",
        "REVIEW:15 done",
    ] {
        assert!(text.contains(needle), "{needle}: {text}");
    }
    plasma_tui_core::update(&mut state, Msg::WorkflowMove { delta: 2 });
    let text = view_text(&state, 120, ROWS)?;
    assert!(text.contains("● running · Opus 5.5"), "{text}");
    assert!(text.contains("still running…"), "{text}");
    assert!(text.contains("x stop · r restart"), "{text}");

    let mut state = screenshot_state()?;
    plasma_tui_core::update(&mut state, Msg::WorkflowCycleFilter);
    let text = view_text(&state, 120, ROWS)?;
    assert!(text.contains("Review · showing 3 running"), "{text}");
    assert!(!text.contains("REVIEW:15"), "{text}");
    Ok(())
}

#[test]
fn a_long_prompt_folds_and_the_card_scrolls_to_its_outcome() -> Test {
    let mut state = large_run(3)?;
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    let folded = view_text(&state, 100, 16)?;
    assert!(folded.contains("… 28 more lines"), "{folded}");

    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    let top = view_text(&state, 100, 16)?;
    assert!(top.contains("prompt line 0"), "{top}");
    assert!(!top.contains("the final result"), "{top}");
    for _ in 0..10 {
        scroll(&mut state, 10, 100, 16);
    }
    let bottom = view_text(&state, 100, 16)?;
    assert!(bottom.contains("the final result"), "{bottom}");
    scroll(&mut state, -1, 100, 16);
    assert_ne!(
        view_text(&state, 100, 16)?,
        bottom,
        "one step up moves the card after overscrolling"
    );
    Ok(())
}

#[test]
fn a_phase_of_thirty_agents_keeps_the_selection_on_screen() -> Test {
    let mut state = large_run(30)?;
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    plasma_tui_core::update(&mut state, Msg::WorkflowMove { delta: 25 });
    let text = view_text(&state, 100, 16)?;
    assert!(text.contains("❯● agent number 25"), "{text}");
    assert!(
        !text.contains("agent number 00"),
        "the rows scrolled: {text}"
    );
    assert!(text.contains("↑ 21–30 of 30"), "{text}");
    Ok(())
}

#[test]
fn the_footer_names_rebound_keys_and_follows_the_glyph_tier() -> Test {
    let mut state = screenshot_state()?;
    state
        .keybinds
        .insert("workflow.pause".to_string(), "P".to_string());
    state
        .keybinds
        .insert("workflow.save".to_string(), String::new());
    let ascii = Theme::new(ColorTier::TrueColor, GlyphTier::Ascii, false);
    let view = plasma_tui::workflow::overlay(&state, 120, ROWS, ascii).ok_or("no overlay")?;
    let footer = progress::plain(&view.footer.ok_or("a footer")?);
    assert_eq!(footer, " ^v select - P pause - f filter - esc back");
    Ok(())
}

#[test]
fn the_live_line_shows_progress_warnings_failure_and_resume_time() -> Test {
    let mut state = workflow_state()?;
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    let rendered = line::line(&live, 5000.0, theme());
    assert_eq!(
        progress::plain(&rendered),
        "● review ⠿⠹⠿⠿ · 1/4 agents · 4s"
    );
    assert_eq!(rendered.spans[0].style.fg, theme().style(TextRole::Done).fg);
    let failed = plasma_tui_core::LiveLine {
        failed: true,
        ..live.clone()
    };
    assert_eq!(
        line::line(&failed, 5000.0, theme()).spans[0].style.fg,
        theme().style(TextRole::Failed).fg
    );

    state.workflow.set_thresholds(LargeRunThresholds {
        agents: 3,
        tokens: 0,
    });
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    let text = progress::plain(&line::line(&live, 5000.0, theme()));
    assert!(text.contains("large run · 4 agents"), "{text}");
    assert!(
        !text.ends_with("4s"),
        "the warning replaces the time: {text}"
    );
    Ok(())
}

#[test]
fn a_held_run_or_task_shows_waiting_with_its_resume_time() -> Test {
    let mut state = workflow_state()?;
    state
        .workflow
        .set_approvals(plasma_tui_core::Approvals::default());
    let task = |status: &str| {
        json!({
            "id": format!("evt_hold_{status}"), "type": "task.updated", "created": 3100.0,
            "data": { "task": {
                "id": "tsk_b2", "title": "Test", "parentID": "ses_1",
                "sessionID": "ses_child2", "status": status, "dependencies": [],
                "background": true, "agent": "verify",
                "workflow": { "runID": "wfr_1", "stepID": "step_b2" },
                "attempt": 1, "waitingUntil": 720000,
                "time": { "created": 1600.0, "updated": 3100.0, "started": 1600.0 }
            }}
        })
    };
    apply(&mut state, vec![task("running")])?;
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    let text = progress::plain(&line::line(&live, 5000.0, theme()));
    assert!(text.contains("waiting · resumes in 12m"), "{text}");
    apply(&mut state, vec![task("completed")])?;
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    assert_eq!(live.resume_at, None, "a finished task holds nothing");

    // A provider hold keeps the run `running` and only sets the resume time.
    apply(
        &mut state,
        vec![json!({
            "id": "evt_waiting", "type": "workflow.run.updated", "created": 3000.0,
            "data": { "run": {
                "id": "wfr_1", "sessionID": "ses_1", "workflow": "review", "source": "project",
                "status": "running", "currentStep": "step_b1", "waitingUntil": 720000,
                "time": { "created": 1000.0, "updated": 3000.0 }
            }}
        })],
    )?;
    let rows = plasma_tui_core::overlay::workflow_rows(&state);
    let row = rows.first().ok_or("expected a list row")?;
    assert!(
        row.detail
            .as_deref()
            .is_some_and(|d| d.contains("resumes in 12m")),
        "{:?}",
        row.detail
    );
    assert_eq!(row.state, plasma_tui_core::RowState::Waiting);
    Ok(())
}

#[test]
fn the_list_and_the_save_dialog_name_runs_and_destinations() -> Test {
    let state = workflow_state()?;
    let rows = plasma_tui_core::overlay::workflow_rows(&state);
    let text = snapshot(&list::lines(&rows, 0, 5000.0, 60, theme()), 60)?;
    assert!(text.starts_with("❯ ● review · 4s · 4 agents"), "{text}");
    assert!(text.contains("ship · ready · launch"), "{text}");

    let dialog = SaveDialog {
        run_id: "wfr_1".to_string(),
        name: "Review Cards".to_string(),
        scope: SaveScope::Personal,
        extension: ".ts",
        error: Some("Refusing to save through a symlink".to_string()),
        overwrite: false,
    };
    let text = snapshot(&save::lines(&dialog, theme()), 80)?;
    assert!(
        text.contains("~/.config/plasma/workflows/review-cards.ts"),
        "{text}"
    );
    assert!(
        text.contains("Refusing to save through a symlink"),
        "{text}"
    );
    Ok(())
}

#[test]
fn workflow_keys_depend_on_the_level_and_stay_rebindable() -> Test {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    let context = |workflow| KeyContext {
        overlay: workflow != WorkflowInput::None,
        workflow,
        ..KeyContext::idle()
    };
    let mut press = |code, map: &KeyMap, input| {
        keys.dispatch(
            KeyEvent::new(code, KeyModifiers::NONE),
            map,
            &context(input),
        )
    };
    use WorkflowInput::{Approval, Detail, List, Progress, Save};
    for (code, input, action) in [
        (KeyCode::Enter, List, Some(Action::WorkflowDrill)),
        (KeyCode::Char('x'), List, Some(Action::Insert('x'))),
        (KeyCode::Char('p'), Progress, Some(Action::WorkflowPause)),
        (KeyCode::Char('x'), Progress, Some(Action::WorkflowStop)),
        (KeyCode::Char('j'), Progress, Some(Action::WorkflowDown)),
        (KeyCode::Esc, Progress, Some(Action::WorkflowBack)),
        (KeyCode::Char('j'), Detail, Some(Action::WorkflowScroll(1))),
        (KeyCode::Down, Detail, Some(Action::WorkflowDown)),
        (KeyCode::Right, Detail, None),
        (
            KeyCode::Char('a'),
            Approval,
            Some(Action::WorkflowApproveAlways),
        ),
        (KeyCode::Char('z'), Save, Some(Action::Insert('z'))),
    ] {
        assert_eq!(press(code, &map, input), action, "{code:?} in {input:?}");
    }
    let rebound = KeyMap {
        workflow_pause: Chord::Plain(KeyCode::Char('z')),
        ..KeyMap::default()
    };
    assert_eq!(
        press(KeyCode::Char('z'), &rebound, Progress),
        Some(Action::WorkflowPause)
    );
    assert_eq!(press(KeyCode::Char('p'), &rebound, Progress), None);
    Ok(())
}

#[test]
fn the_overlay_delegates_to_the_workflow_view_and_the_approvals_list() -> Test {
    let mut state = workflow_state()?;
    plasma_tui_core::update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Workflows,
        },
    );
    plasma_tui_core::update(&mut state, Msg::WorkflowRecentLoaded(Vec::new()));
    let overlay = plasma_tui::overlays::view(&state, 5000.0, 78, theme())
        .ok_or("expected the workflow list")?;
    assert_eq!(overlay.title, "workflows");

    plasma_tui_core::update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_1".to_string(),
        },
    );
    let overlay = plasma_tui::overlays::view_in(&state, 5000.0, 78, ROWS, theme())
        .ok_or("expected the workflow view")?;
    assert_eq!(overlay.title, "workflow");
    assert_eq!(overlay.lines.len(), ROWS, "the view fills the dialog");

    plasma_tui_core::update(&mut state, Msg::PopOverlay);
    plasma_tui_core::update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Approvals,
        },
    );
    let mut approvals = plasma_tui_core::Approvals::default();
    approvals.grant("/work/proj", "review", "abc");
    plasma_tui_core::update(&mut state, Msg::StateLoaded(approvals));
    let overlay = plasma_tui::overlays::view(&state, 5000.0, 78, theme())
        .ok_or("expected the approvals list")?;
    let text: String = overlay.lines.iter().map(progress::plain).collect();
    assert!(
        text.contains("review") && text.contains("x revoke"),
        "{text}"
    );
    Ok(())
}

/// A run with one phase of `agents` agents, the first carrying a long prompt
/// and a result.
fn large_run(agents: usize) -> Result<AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    let mut events = vec![
        json!({
            "id": "evt_run", "type": "workflow.run.updated", "created": 1000.0,
            "data": { "run": {
                "id": "wfr_big", "sessionID": "ses_1", "workflow": "fanout", "source": "project",
                "status": "running", "time": { "created": 1000.0, "updated": 1000.0 }
            }}
        }),
        json!({
            "id": "evt_phase", "type": "workflow.step.updated", "created": 1000.0,
            "data": { "step": {
                "runID": "wfr_big", "id": "phase#1", "kind": "phase", "title": "Fan out",
                "state": "running", "attempt": 1,
                "time": { "created": 1000.0, "updated": 1000.0, "started": 1000.0 }
            }}
        }),
    ];
    let prompt: String = (0..30)
        .map(|index| format!("prompt line {index}\n"))
        .collect();
    for index in 0..agents {
        events.push(json!({
            "id": format!("evt_step_{index}"), "type": "workflow.step.updated",
            "created": 1001.0 + index as f64,
            "data": { "step": {
                "runID": "wfr_big", "id": format!("step_{index}"), "kind": "task",
                "title": format!("agent number {index:02}"),
                "state": if index == 0 { "completed" } else { "running" },
                "attempt": 1,
                "input": { "prompt": if index == 0 { prompt.clone() } else { "short".to_string() } },
                "result": if index == 0 { json!("the final result") } else { json!(null) },
                "time": { "created": 1000.0, "updated": 1001.0, "started": 1001.0 }
            }}
        }));
    }
    apply(&mut state, events)?;
    plasma_tui_core::update(
        &mut state,
        Msg::WorkflowOpen {
            run_id: "wfr_big".to_string(),
        },
    );
    Ok(state)
}

fn scroll(state: &mut AppState, delta: isize, width: u16, rows: usize) {
    let max = plasma_tui::workflow::scroll_limit(state, width, rows, theme());
    plasma_tui_core::update(state, Msg::WorkflowScroll { delta, max });
}

#[test]
fn a_ten_phase_launch_keeps_the_answers_pinned_and_reaches_the_whole_script() -> Test {
    let mut state = AppState::default();
    state
        .workflow
        .set_dialog(Some(plasma_tui_core::WorkflowDialog::Approval(
            ApprovalDialog {
                session_id: "ses_1".to_string(),
                workflow: "review".to_string(),
                project: "/work/proj".to_string(),
                phases: (0..10)
                    .map(|index| {
                        serde_json::from_value(json!({ "title": format!("Phase {index}") }))
                    })
                    .collect::<Result<_, _>>()?,
                script: Some(
                    (0..40)
                        .map(|index| format!("script line {index}\n"))
                        .collect(),
                ),
                script_error: None,
                digest: "0123456789abcdef".to_string(),
                scroll: 0,
            },
        )));
    let view = plasma_tui::workflow::overlay(&state, 80, ROWS, theme()).ok_or("no overlay")?;
    assert!(view.lines.len() <= usize::from(plasma_tui::overlays::OVERLAY_ROWS));
    let top = view_text(&state, 80, ROWS)?;
    assert!(top.contains("launch review"), "{top}");
    assert!(top.contains("Phase 0"), "{top}");
    assert!(
        top.contains("digest 01234567 · o once · a always · d deny"),
        "{top}"
    );
    for _ in 0..10 {
        scroll(&mut state, 10, 80, ROWS);
    }
    let bottom = view_text(&state, 80, ROWS)?;
    assert!(bottom.contains("script line 39"), "{bottom}");
    assert!(bottom.contains("digest 01234567"), "{bottom}");
    scroll(&mut state, -1, 80, ROWS);
    assert_ne!(
        view_text(&state, 80, ROWS)?,
        bottom,
        "one step up moves the view after overscrolling"
    );
    Ok(())
}
