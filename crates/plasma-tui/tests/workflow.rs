//! Workflow rendering against Claude Code's `/workflows` view: the two-pane
//! phases and agents layout at 120 columns, the stacked layout at 60, agent
//! cards, the footer, the live line, the list, the save dialog, launch
//! consent and the consent file.

mod common;

use common::ready;

type Test = Result<(), Box<dyn std::error::Error>>;
use plasma_protocol::WorkflowDefinition;
use plasma_tui::keys::{Action, Chord, KeyContext, KeyMap, KeyState, WorkflowInput};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::workflow::{approve, line, list, progress, save};
use plasma_tui_core::{
    AppState, ApprovalDialog, LargeRunThresholds, Msg, Overlay, SaveDialog, SaveScope,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use serde_json::json;
use std::path::PathBuf;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn with_run(state: &mut AppState) -> Test {
    plasma_tui_core::update(
        state,
        Msg::LocationLoaded(Box::new(serde_json::from_value(json!({
            "directory": "/work/proj",
            "project": { "id": "proj_1", "directory": "/work/proj", "canonical": "/work/proj" }
        }))?)),
    );
    for event in [
        json!({
            "id": "evt_run",
            "type": "workflow.run.updated",
            "created": 1000.0,
            "data": { "run": {
                "id": "wfr_1",
                "sessionID": "ses_1",
                "workflow": "review",
                "source": "project",
                "status": "running",
                "currentStep": "step_b1",
                "projection": { "agents": 4, "tokens": 1000, "projectedTokens": 200000 },
                "time": { "created": 1000.0, "updated": 3000.0 }
            }}
        }),
        json!({
            "id": "evt_phase_a",
            "type": "workflow.step.updated",
            "created": 1000.0,
            "data": { "step": {
                "runID": "wfr_1", "id": "phase#1", "kind": "phase", "title": "Plan",
                "state": "completed", "attempt": 1,
                "time": { "created": 1000.0, "updated": 1500.0, "started": 1000.0, "completed": 1500.0 }
            }}
        }),
        json!({
            "id": "evt_phase_b",
            "type": "workflow.step.updated",
            "created": 1500.0,
            "data": { "step": {
                "runID": "wfr_1", "id": "phase#2", "kind": "phase",
                "title": "Build the workflow parity surface today now",
                "state": "running", "attempt": 1,
                "time": { "created": 1000.0, "updated": 1500.0, "started": 1500.0 }
            }}
        }),
        json!({
            "id": "evt_phase_c",
            "type": "workflow.step.updated",
            "created": 1000.0,
            "data": { "step": {
                "runID": "wfr_1", "id": "phase#3", "kind": "phase", "title": "Verify",
                "state": "pending", "attempt": 1,
                "time": { "created": 1000.0, "updated": 1000.0 }
            }}
        }),
        json!({
            "id": "evt_step_a",
            "type": "workflow.step.updated",
            "created": 1100.0,
            "data": { "step": {
                "runID": "wfr_1", "id": "step_a1", "kind": "task", "title": "Survey",
                "state": "completed", "attempt": 1, "taskID": "tsk_a1",
                "input": { "prompt": "Survey the tree" },
                "time": { "created": 1000.0, "updated": 1400.0, "started": 1100.0, "completed": 1400.0 }
            }}
        }),
        json!({
            "id": "evt_step_b1",
            "type": "workflow.step.updated",
            "created": 1600.0,
            "data": { "step": {
                "runID": "wfr_1", "id": "step_b1", "kind": "task", "title": "Implement",
                "state": "running", "attempt": 2, "taskID": "tsk_b1",
                "input": { "prompt": "Implement the workflow surface" },
                "time": { "created": 1000.0, "updated": 3000.0, "started": 1600.0 }
            }}
        }),
        json!({
            "id": "evt_step_b2",
            "type": "workflow.step.updated",
            "created": 1600.0,
            "data": { "step": {
                "runID": "wfr_1", "id": "step_b2", "kind": "task", "title": "Test",
                "state": "running", "attempt": 1, "taskID": "tsk_b2",
                "time": { "created": 1000.0, "updated": 2900.0, "started": 1600.0 }
            }}
        }),
        json!({
            "id": "evt_task_b1",
            "type": "task.updated",
            "created": 3000.0,
            "data": { "task": {
                "id": "tsk_b1", "title": "Implement", "parentID": "ses_1",
                "sessionID": "ses_child", "status": "waiting", "dependencies": [],
                "background": true, "agent": "build",
                "workflow": { "runID": "wfr_1", "stepID": "step_b1" },
                "attempt": 2, "stalled": true,
                "usage": { "cost": 0.5, "tokens": { "input": 700, "output": 300, "reasoning": 0, "cache": { "read": 0, "write": 0 } } },
                "time": { "created": 1600.0, "updated": 3000.0, "started": 1600.0 }
            }}
        }),
        json!({
            "id": "evt_task_b2",
            "type": "task.updated",
            "created": 2900.0,
            "data": { "task": {
                "id": "tsk_b2", "title": "Test", "parentID": "ses_1",
                "sessionID": "ses_child2", "status": "running", "dependencies": [],
                "background": true, "agent": "verify",
                "workflow": { "runID": "wfr_1", "stepID": "step_b2" },
                "attempt": 1,
                "time": { "created": 1600.0, "updated": 2900.0, "started": 1600.0 }
            }}
        }),
        json!({
            "id": "evt_child_task",
            "type": "task.updated",
            "created": 2800.0,
            "data": { "task": {
                "id": "tsk_child", "title": "write tests", "parentID": "ses_child",
                "sessionID": "ses_nested", "status": "completed", "dependencies": [],
                "background": true, "agent": "verify",
                "time": { "created": 2000.0, "updated": 2800.0, "started": 2000.0, "completed": 2800.0 }
            }}
        }),
    ] {
        let event = serde_json::from_value(event)?;
        plasma_tui_core::update(state, Msg::Event(Box::new(event)));
    }
    Ok(())
}

fn workflow_state() -> Result<AppState, Box<dyn std::error::Error>> {
    let mut state = ready();
    with_run(&mut state)?;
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

/// One agent: its step and the task that runs it.
#[allow(clippy::too_many_arguments)]
fn agent_events(
    index: usize,
    label: &str,
    phase: &str,
    model: &str,
    tokens: u64,
    started: f64,
    ended: Option<f64>,
    progress: Option<f64>,
) -> [serde_json::Value; 2] {
    let state = if ended.is_some() {
        "completed"
    } else {
        "running"
    };
    let updated = ended.unwrap_or(started);
    [
        json!({
            "id": format!("evt_step_{index}"), "type": "workflow.step.updated", "created": updated,
            "data": { "step": {
                "runID": "wfr_sf", "id": format!("a{index}"), "kind": "task", "title": label,
                "state": state, "attempt": 1, "index": index, "phase": phase,
                "model": format!("anthropic/claude-{model}-5-5"), "taskID": format!("tsk_{index}"),
                "lastProgressAt": progress,
                "input": { "prompt": format!("Review {label}") },
                "result": if ended.is_some() { json!({ "text": format!("{label} done") }) } else { json!(null) },
                "time": { "created": 0.0, "updated": updated, "started": started, "completed": ended }
            }}
        }),
        json!({
            "id": format!("evt_task_{index}"), "type": "task.updated", "created": updated,
            "data": { "task": {
                "id": format!("tsk_{index}"), "title": label, "parentID": "ses_1",
                "sessionID": format!("ses_a{index}"), "status": state, "dependencies": [],
                "background": true,
                "workflow": { "runID": "wfr_sf", "stepID": format!("a{index}") },
                "usage": { "cost": 0.0, "tokens": { "input": tokens, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } } },
                "time": { "created": 0.0, "updated": updated, "started": started, "completed": ended }
            }}
        }),
    ]
}

/// The run in the reference screenshot: 55 of 59 agents done after 14m26s,
/// the Review phase selected with the pointer on its sixteenth agent.
fn screenshot_state() -> Result<AppState, Box<dyn std::error::Error>> {
    const NOW: f64 = 866_000.0;
    let mut state = ready();
    plasma_tui_core::update(&mut state, Msg::Tick { now: NOW });
    let mut events = vec![json!({
        "id": "evt_run", "type": "workflow.run.updated", "created": 0.0,
        "data": { "run": {
            "id": "wfr_sf", "sessionID": "ses_1", "workflow": "sf-assemble-conductor",
            "source": "dynamic", "status": "running", "path": "/work/proj/.plasma/runs/wfr_sf.js",
            "description": "sf:assemble conductor: squads plan, build, cross-review, verify and merge their cards, reporting every step to Endurance",
            "time": { "created": 0.0, "updated": NOW }
        }}
    })];
    for (index, title) in [
        "Plan",
        "Build",
        "Review",
        "Verify",
        "Merge",
        "Acceptance",
        "Ship",
    ]
    .iter()
    .enumerate()
    {
        events.push(json!({
            "id": format!("evt_phase_{index}"), "type": "workflow.step.updated", "created": 0.0,
            "data": { "step": {
                "runID": "wfr_sf", "id": format!("phase#{}", index + 1), "kind": "phase",
                "title": title, "state": "pending", "attempt": 1,
                "time": { "created": 0.0, "updated": 0.0 }
            }}
        }));
    }
    let mut index = 0;
    let mut push = |events: &mut Vec<serde_json::Value>,
                    label: &str,
                    phase: &str,
                    model: &str,
                    tokens: u64,
                    duration: f64,
                    running: Option<f64>| {
        index += 1;
        let (started, ended, progress) = match running {
            Some(idle) => (NOW - duration, None, Some(NOW - idle)),
            None => (100_000.0, Some(100_000.0 + duration), None),
        };
        events.extend(agent_events(
            index, label, phase, model, tokens, started, ended, progress,
        ));
    };
    for card in 0..28 {
        push(
            &mut events,
            &format!("PLAN:card-{card}"),
            "Plan",
            "opus",
            40_000,
            60_000.0,
            None,
        );
    }
    for card in 0..6 {
        push(
            &mut events,
            &format!("BUILD:card-{card}"),
            "Build",
            "opus",
            50_000,
            90_000.0,
            None,
        );
    }
    for (label, model, tokens, duration, running) in [
        (
            "EVIDENCE:END-1769:review-correctness-1",
            "opus",
            92_400,
            223_000.0,
            None,
        ),
        (
            "EVIDENCE:END-1769:review-guidelines-1",
            "opus",
            93_500,
            99_000.0,
            None,
        ),
        (
            "EVIDENCE:END-1772:review-correctness-1",
            "opus",
            91_700,
            215_000.0,
            None,
        ),
        (
            "EVIDENCE:END-1772:review-guidelines-1",
            "opus",
            70_000,
            51_000.0,
            None,
        ),
        (
            "PLATFORM:END-1771:review-correctness-1",
            "opus",
            95_200,
            238_000.0,
            None,
        ),
        (
            "PLATFORM:END-1771:review-guidelines-1",
            "opus",
            69_800,
            81_000.0,
            None,
        ),
        ("EVIDENCE:END-1772:fix-1", "haiku", 82_700, 159_000.0, None),
        (
            "PLATFORM:END-1774:review-correctness-1",
            "opus",
            94_000,
            182_000.0,
            None,
        ),
        ("EVIDENCE:END-1769:fix-1", "haiku", 86_500, 147_000.0, None),
        (
            "PLATFORM:END-1774:review-guidelines-1",
            "opus",
            91_600,
            132_000.0,
            None,
        ),
        (
            "ATLAS:END-1770:review-correctness-1",
            "opus",
            116_100,
            290_000.0,
            None,
        ),
        (
            "ATLAS:END-1770:review-guidelines-1",
            "opus",
            95_600,
            185_000.0,
            None,
        ),
        (
            "ATLAS:END-1773:review-correctness-1",
            "opus",
            82_700,
            143_000.0,
            None,
        ),
        ("PLATFORM:END-1774:fix-1", "haiku", 67_700, 88_000.0, None),
        (
            "ATLAS:END-1773:review-guidelines-1",
            "opus",
            78_000,
            103_000.0,
            None,
        ),
        (
            "EVIDENCE:END-1769:review-correctness-2",
            "opus",
            94_200,
            229_000.0,
            None,
        ),
        (
            "EVIDENCE:END-1769:review-guidelines-2",
            "opus",
            80_000,
            98_000.0,
            None,
        ),
        ("ATLAS:END-1773:fix-1", "haiku", 73_800, 88_000.0, None),
        (
            "EVIDENCE:END-1772:review-correctness-2",
            "opus",
            71_800,
            164_000.0,
            Some(130_000.0),
        ),
        ("ATLAS:END-1770:fix-1", "haiku", 74_500, 102_000.0, None),
        (
            "EVIDENCE:END-1772:review-guidelines-2",
            "opus",
            75_200,
            74_000.0,
            Some(5_000.0),
        ),
        (
            "PLATFORM:END-1774:review-correctness-2",
            "opus",
            78_400,
            37_000.0,
            Some(2_000.0),
        ),
        (
            "EVIDENCE:END-1769:fix-2",
            "haiku",
            61_900,
            37_000.0,
            Some(1_000.0),
        ),
    ] {
        push(
            &mut events,
            label,
            "Review",
            model,
            tokens,
            duration,
            running,
        );
    }
    push(
        &mut events,
        "VERIFY:all",
        "Verify",
        "opus",
        30_000,
        60_000.0,
        None,
    );
    push(
        &mut events,
        "MERGE:all",
        "Merge",
        "opus",
        20_000,
        30_000.0,
        None,
    );
    for event in events {
        plasma_tui_core::update(
            &mut state,
            Msg::Event(Box::new(serde_json::from_value(event)?)),
        );
    }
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
fn the_view_matches_the_claude_code_layout_at_120_columns() -> Test {
    let state = screenshot_state()?;
    let text = view_text(&state, 120, ROWS)?;
    assert_eq!(text, SCREENSHOT_120);
    assert!(
        text.lines()
            .all(|row| plasma_tui::layout::measure(row) <= 120)
    );
    Ok(())
}

const SCREENSHOT_120: &str = r#"────────────────────────────────────────────────────────────────────────────────────────────────────────────────────────
 sf-assemble-conductor
 sf:assemble conductor: squads plan, build, cross-review, verify and merge their cards, reportin… 55/59 agents · 14m26s

 ╭ Phases ──────────┬ Review · 23 agents ─────────────────────────────────────────────────────────────────────────────╮
 │   ✔ Plan   28/28 │  ✔ EVIDENCE:END-1769:review-correctness-1 Opus 5.5 · 92.4k tok                            3m43s │
 │   ✔ Build    6/6 │  ✔ EVIDENCE:END-1769:review-guidelines-1  Opus 5.5 · 93.5k tok                            1m39s │
 │   3 Review 19/23 │  ✔ EVIDENCE:END-1772:review-correctness-1 Opus 5.5 · 91.7k tok                            3m35s │
 │   ✔ Verify   1/1 │  ✔ EVIDENCE:END-1772:review-guidelines-1  Opus 5.5 · 70k tok                                51s │
 │   ✔ Merge    1/1 │  ✔ PLATFORM:END-1771:review-correctness-1 Opus 5.5 · 95.2k tok                            3m58s │
 │   6 Acceptance   │  ✔ PLATFORM:END-1771:review-guidelines-1  Opus 5.5 · 69.8k tok                            1m21s │
 │   7 Ship         │  ✔ EVIDENCE:END-1772:fix-1                Haiku 5.5 · 82.7k tok                           2m39s │
 │                  │  ✔ PLATFORM:END-1774:review-correctness-1 Opus 5.5 · 94k tok                              3m02s │
 │                  │  ✔ EVIDENCE:END-1769:fix-1                Haiku 5.5 · 86.5k tok                           2m27s │
 │                  │  ✔ PLATFORM:END-1774:review-guidelines-1  Opus 5.5 · 91.6k tok                            2m12s │
 │                  │  ✔ ATLAS:END-1770:review-correctness-1    Opus 5.5 · 116.1k tok                           4m50s │
 │                  │  ✔ ATLAS:END-1770:review-guidelines-1     Opus 5.5 · 95.6k tok                            3m05s │
 │                  │  ✔ ATLAS:END-1773:review-correctness-1    Opus 5.5 · 82.7k tok                            2m23s │
 │                  │  ✔ PLATFORM:END-1774:fix-1                Haiku 5.5 · 67.7k tok                           1m28s │
 │                  │  ✔ ATLAS:END-1773:review-guidelines-1     Opus 5.5 · 78k tok                              1m43s │
 │                  │ ❯✔ EVIDENCE:END-1769:review-correctness-2 Opus 5.5 · 94.2k tok                            3m49s │
 │                  │  ✔ EVIDENCE:END-1769:review-guidelines-2  Opus 5.5 · 80k tok                              1m38s │
 │                  │  ✔ ATLAS:END-1773:fix-1                   Haiku 5.5 · 73.8k tok                           1m28s │
 │                  │  ● EVIDENCE:END-1772:review-correctness-2 Opus 5.5 · 71.8k tok · idle 2m 10s              2m44s │
 │                  │  ✔ ATLAS:END-1770:fix-1                   Haiku 5.5 · 74.5k tok                           1m42s │
 │                  │  ● EVIDENCE:END-1772:review-guidelines-2  Opus 5.5 · 75.2k tok                            1m14s │
 │                  │  ● PLATFORM:END-1774:review-correctness-2 Opus 5.5 · 78.4k tok                              37s │
 │                  │  ● EVIDENCE:END-1769:fix-2                Haiku 5.5 · 61.9k tok                             37s │
 │                  │                                                                                                 │
 ╰──────────────────┴─────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ select · p pause · f filter · esc back · s save"#;

#[test]
fn the_view_stacks_its_panes_below_sixty_four_columns() -> Test {
    let state = screenshot_state()?;
    let text = view_text(&state, 60, 24)?;
    assert_eq!(text, NARROW_60);
    assert!(
        text.lines()
            .all(|row| plasma_tui::layout::measure(row) <= 60)
    );
    Ok(())
}

const NARROW_60: &str = r#"────────────────────────────────────────────────────────────
 sf-assemble-conductor
 sf:assemble conductor: squads plan,… 55/59 agents · 14m26s

  ✔ Plan         28/28
  ✔ Build        6/6
❯ 3 Review       19/23
  ✔ Verify       1/1
  ✔ Merge        1/1
  6 Acceptance
  7 Ship
 ╭────────────────────────────────────────────────────────╮
 │ Review                                                 │
 │ 23 agents                                              │
 │                                                        │
 │   ✔ ATLAS:END-1770:review… Opus 5.5 · 95.6k tok  3m05s │
 │   ✔ ATLAS:END-1773:review… Opus 5.5 · 82.7k tok  2m23s │
 │   ✔ PLATFORM:END-1774:fix… Haiku 5.5 · 67.7k t…  1m28s │
 │   ✔ ATLAS:END-1773:review… Opus 5.5 · 78k tok    1m43s │
 │ ❯ ✔ EVIDENCE:END-1769:rev… Opus 5.5 · 94.2k tok  3m49s │
 │   ✔ EVIDENCE:END-1769:rev… Opus 5.5 · 80k tok    1m38s │
 │   ✔ ATLAS:END-1773:fix-1   Haiku 5.5 · 73.8k t…  1m28s │
 │   ● EVIDENCE:END-1772:rev… Opus 5.5 · 71.8k to…  2m44s │
 ╰─────────────────────────────────────── ↑ 12–19 of 23 ↓ ╯
 ↑↓ select · p pause · f filter · esc back · s save"#;

#[test]
fn the_selection_takes_its_own_colour_and_states_keep_theirs() -> Test {
    let state = screenshot_state()?;
    let view = plasma_tui::workflow::overlay(&state, 120, ROWS, theme()).ok_or("no overlay")?;
    let selected = theme().style(TextRole::Selected).fg;
    let done = theme().style(TextRole::Done).fg;
    let find = |needle: &str| {
        view.lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .find(|span| span.content.trim_end() == needle)
            .map(|span| span.style.fg)
    };
    assert_eq!(find("Review"), Some(selected), "the selected phase");
    assert_eq!(find("19/23"), Some(selected), "its count");
    assert_eq!(
        find("Plan"),
        Some(ratatui::style::Style::default().fg),
        "an unselected phase keeps the body text"
    );
    assert_eq!(
        find("EVIDENCE:END-1769:review-correctness-2"),
        Some(selected),
        "the selected agent"
    );
    assert_eq!(find("✔"), Some(done), "a done glyph keeps its state");
    assert_eq!(
        find(" sf-assemble-conductor"),
        Some(theme().style(TextRole::Title).fg)
    );
    Ok(())
}

#[test]
fn an_agent_card_shows_its_status_prompt_activity_and_outcome() -> Test {
    let mut state = screenshot_state()?;
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    let text = view_text(&state, 120, ROWS)?;
    assert!(text.contains("✔ Completed · Opus 5.5"), "{text}");
    assert!(text.contains("94.2k tok · 3m 49s"), "{text}");
    assert!(text.contains("Prompt"), "{text}");
    assert!(
        text.contains("Review EVIDENCE:END-1769:review-correctness-2"),
        "{text}"
    );
    assert!(text.contains("Activity"), "{text}");
    assert!(text.contains("No tool calls."), "{text}");
    assert!(text.contains("Outcome"), "{text}");
    assert!(
        text.contains("EVIDENCE:END-1769:review-correctness-2 done"),
        "{text}"
    );
    assert!(
        text.contains("↑↓ agent · p pause · esc back · s save"),
        "{text}"
    );

    // A running agent's card says so and its footer offers stop and restart.
    plasma_tui_core::update(&mut state, Msg::WorkflowMove { delta: 3 });
    let text = view_text(&state, 120, ROWS)?;
    assert!(text.contains("● Running · Opus 5.5"), "{text}");
    assert!(text.contains("idle 2m 10s"), "{text}");
    assert!(text.contains("Still running…"), "{text}");
    assert!(
        text.contains("↑↓ agent · x stop · r restart · p pause · esc back · s save"),
        "{text}"
    );
    Ok(())
}

#[test]
fn a_long_prompt_folds_and_the_card_scrolls_to_its_outcome() -> Test {
    let mut state = large_run(3)?;
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    let folded = view_text(&state, 100, 16)?;
    assert!(folded.contains("Prompt · 30 lines · ⏎ expand"), "{folded}");
    assert!(folded.contains("… 28 more lines"), "{folded}");
    assert!(folded.contains("⏎ expand"), "{folded}");

    plasma_tui_core::update(&mut state, Msg::WorkflowDrill);
    let top = view_text(&state, 100, 16)?;
    assert!(top.contains("prompt line 0"), "{top}");
    assert!(!top.contains("the final result"), "{top}");
    assert!(top.contains("j/k scroll"), "{top}");
    assert!(top.contains("⏎ collapse"), "{top}");
    for _ in 0..10 {
        scroll(&mut state, 10, 100, 16);
    }
    let bottom = view_text(&state, 100, 16)?;
    assert!(bottom.contains("the final result"), "{bottom}");
    assert!(bottom.contains("esc back"), "{bottom}");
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
    assert!(view_text(&state, 100, 16)?.contains("agent number 00"));
    plasma_tui_core::update(&mut state, Msg::WorkflowMove { delta: 25 });
    let text = view_text(&state, 100, 16)?;
    assert!(text.contains("❯● agent number 25"), "{text}");
    assert!(
        !text.contains("agent number 00"),
        "the rows scrolled: {text}"
    );
    assert!(
        text.contains("↑ 21–30 of 30"),
        "the pane names its window: {text}"
    );
    assert!(text.contains("Fan out · 30 agents"), "{text}");
    Ok(())
}

#[test]
fn the_filter_shows_in_the_pane_title_and_the_footer() -> Test {
    let mut state = screenshot_state()?;
    plasma_tui_core::update(&mut state, Msg::WorkflowCycleFilter);
    let text = view_text(&state, 120, ROWS)?;
    assert!(text.contains("Review · showing 4 running"), "{text}");
    assert!(text.contains("f filter: running"), "{text}");
    assert!(!text.contains("review-correctness-1"), "{text}");
    Ok(())
}

#[test]
fn the_phases_level_offers_stopping_the_workflow() -> Test {
    let mut state = screenshot_state()?;
    plasma_tui_core::update(&mut state, Msg::WorkflowBack);
    let text = view_text(&state, 120, ROWS)?;
    assert!(
        text.ends_with("↑↓ select · x stop workflow · p pause · esc back · s save"),
        "{text}"
    );
    assert!(text.contains("❯ 3 Review"), "{text}");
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
fn the_live_line_shows_a_dot_name_bar_agents_and_time() -> Test {
    let mut state = workflow_state()?;
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    let rendered = line::line(&live, 5000.0, theme());
    assert_eq!(
        progress::plain(&rendered),
        "● review ⠿⠹⠿⠿ · 1/4 agents · 4s"
    );
    assert_eq!(rendered.spans[0].style.fg, theme().style(TextRole::Done).fg);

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
fn a_finished_bar_fills_and_a_failure_turns_the_dot_red() {
    let finished = line::bar(4, 4, false, 0.0, theme());
    assert_eq!(
        finished
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>(),
        "⠿⠿⠿⠿"
    );
    let live = plasma_tui_core::LiveLine {
        run_id: "wfr_1".to_string(),
        name: "review".to_string(),
        agents_done: 1,
        agents_total: 2,
        running: true,
        failed: true,
        started: 0.0,
        ended: None,
        resume_at: None,
        warning: None,
    };
    let rendered = line::line(&live, 61_000.0, theme());
    assert_eq!(
        rendered.spans[0].style.fg,
        theme().style(TextRole::Failed).fg
    );
    assert!(progress::plain(&rendered).ends_with("1m01s"));
}

#[test]
fn the_list_leads_each_run_with_its_icon_and_time() -> Test {
    let state = workflow_state()?;
    let rows = plasma_tui_core::overlay::workflow_rows(&state);
    let sixty = snapshot(&list::lines(&rows, 0, 5000.0, 60, theme()), 60)?;
    assert_eq!(
        sixty,
        "❯ ● review · 4s · 4 agents · 1k tok\n  ship · ready · launch · 2 phases · project · Ship the par→"
    );
    Ok(())
}

#[test]
fn the_save_dialog_shows_the_destination_and_the_servers_refusal() -> Test {
    let dialog = SaveDialog {
        run_id: "wfr_1".to_string(),
        name: "Review Cards".to_string(),
        scope: SaveScope::Personal,
        extension: ".ts",
        error: Some(
            "Refusing to save through a symlink: /work/proj/.plasma/workflows/review.ts"
                .to_string(),
        ),
        overwrite: false,
    };
    let text = snapshot(&save::lines(&dialog, theme()), 80)?;
    assert_eq!(
        text,
        "User scope · ~/.config/plasma/workflows/review-cards.ts\n\nSave as:\n❯ Review Cards▊\nRefusing to save through a symlink: /work/proj/.plasma/workflows/review.ts\nenter save · tab toggle scope · esc cancel"
    );
    Ok(())
}

#[test]
fn workflow_keys_follow_claude_code_and_stay_rebindable() -> Test {
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    let context = |workflow| KeyContext {
        overlay: workflow != WorkflowInput::None,
        workflow,
        ..KeyContext::idle()
    };
    let key = |code| {
        ratatui::crossterm::event::KeyEvent::new(
            code,
            ratatui::crossterm::event::KeyModifiers::NONE,
        )
    };
    use ratatui::crossterm::event::KeyCode;
    assert_eq!(
        keys.dispatch(key(KeyCode::Enter), &map, &context(WorkflowInput::List)),
        Some(Action::WorkflowDrill)
    );
    // Typing in the list filters it: no letter stops a run or opens a dialog.
    for value in ['s', 'm', 'o', 'k', 'e', 'x', 'a', 'j'] {
        assert_eq!(
            keys.dispatch(
                key(KeyCode::Char(value)),
                &map,
                &context(WorkflowInput::List)
            ),
            Some(Action::Insert(value)),
            "{value} filters the list"
        );
    }
    for (code, action) in [
        (KeyCode::Char('p'), Action::WorkflowPause),
        (KeyCode::Char('x'), Action::WorkflowStop),
        (KeyCode::Char('r'), Action::WorkflowRestart),
        (KeyCode::Char('s'), Action::WorkflowSave),
        (KeyCode::Char('f'), Action::WorkflowFilter),
        (KeyCode::Char(' '), Action::WorkflowClose),
        (KeyCode::Down, Action::WorkflowDown),
        (KeyCode::Up, Action::WorkflowUp),
        (KeyCode::Char('j'), Action::WorkflowDown),
        (KeyCode::Char('k'), Action::WorkflowUp),
        (KeyCode::PageDown, Action::WorkflowPageDown),
        (KeyCode::PageUp, Action::WorkflowPageUp),
        (KeyCode::Enter, Action::WorkflowDrill),
        (KeyCode::Right, Action::WorkflowDrill),
        (KeyCode::Left, Action::WorkflowBack),
        (KeyCode::Esc, Action::WorkflowBack),
    ] {
        assert_eq!(
            keys.dispatch(key(code), &map, &context(WorkflowInput::Progress)),
            Some(action),
            "{code:?}"
        );
    }
    // On a card the arrows change agent and j/k scroll it.
    for (code, action) in [
        (KeyCode::Down, Action::WorkflowDown),
        (KeyCode::Up, Action::WorkflowUp),
        (KeyCode::Char('j'), Action::WorkflowScroll(1)),
        (KeyCode::Char('k'), Action::WorkflowScroll(-1)),
        (KeyCode::PageDown, Action::WorkflowScroll(10)),
        (KeyCode::Enter, Action::WorkflowDrill),
        (KeyCode::Left, Action::WorkflowBack),
        (KeyCode::Char('x'), Action::WorkflowStop),
    ] {
        assert_eq!(
            keys.dispatch(key(code), &map, &context(WorkflowInput::Detail)),
            Some(action),
            "{code:?}"
        );
    }
    assert_eq!(
        keys.dispatch(key(KeyCode::Right), &map, &context(WorkflowInput::Detail)),
        None
    );
    for (value, action) in [
        ('o', Action::WorkflowApproveOnce),
        ('a', Action::WorkflowApproveAlways),
        ('d', Action::WorkflowApproveDeny),
    ] {
        assert_eq!(
            keys.dispatch(
                key(KeyCode::Char(value)),
                &map,
                &context(WorkflowInput::Approval)
            ),
            Some(action)
        );
    }
    assert_eq!(
        keys.dispatch(key(KeyCode::Down), &map, &context(WorkflowInput::Approval)),
        Some(Action::WorkflowScroll(1))
    );
    assert_eq!(
        keys.dispatch(key(KeyCode::Char('z')), &map, &context(WorkflowInput::Save)),
        Some(Action::Insert('z'))
    );

    let rebound = KeyMap {
        workflow_pause: Chord::Plain(KeyCode::Char('z')),
        ..KeyMap::default()
    };
    assert_eq!(
        keys.dispatch(
            key(KeyCode::Char('z')),
            &rebound,
            &context(WorkflowInput::Progress)
        ),
        Some(Action::WorkflowPause)
    );
    assert_eq!(
        keys.dispatch(
            key(KeyCode::Char('p')),
            &rebound,
            &context(WorkflowInput::Progress)
        ),
        None
    );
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
    plasma_tui_core::update(
        &mut state,
        Msg::WorkflowDefinitionsLoaded {
            session_id: "ses_1".to_string(),
            definitions: serde_json::from_value::<Vec<WorkflowDefinition>>(json!([
                {
                    "name": "review",
                    "phases": [{ "title": "Plan" }],
                    "source": "project",
                    "path": ".plasma/workflows/review.ts"
                }
            ]))?,
        },
    );
    plasma_tui_core::update(&mut state, Msg::WorkflowRecentLoaded(Vec::new()));
    let overlay = plasma_tui::overlays::view(&state, 5000.0, 78, theme())
        .ok_or("expected the workflow list")?;
    assert_eq!(overlay.title, "workflows");
    assert!(progress::plain(&overlay.lines[1]).contains("launch"));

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
    let text = overlay
        .lines
        .iter()
        .map(progress::plain)
        .collect::<Vec<String>>()
        .join("\n");
    assert!(text.contains("1/4 agents"), "{text}");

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
    let text = overlay
        .lines
        .iter()
        .map(progress::plain)
        .collect::<Vec<String>>()
        .join("\n");
    assert!(text.contains("review"));
    assert!(text.contains("x revoke"));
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
    for event in events {
        plasma_tui_core::update(
            &mut state,
            Msg::Event(Box::new(serde_json::from_value(event)?)),
        );
    }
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

fn overlay_text(state: &AppState) -> Result<String, Box<dyn std::error::Error>> {
    let view = plasma_tui::workflow::overlay(state, 80, ROWS, theme()).ok_or("no overlay")?;
    assert!(view.lines.len() <= usize::from(plasma_tui::overlays::OVERLAY_ROWS));
    let mut lines = view.lines.clone();
    lines.extend(view.footer);
    snapshot(&lines, 80)
}

#[test]
fn a_waiting_run_shows_its_resume_time() -> Test {
    let mut state = workflow_state()?;
    state
        .workflow
        .set_approvals(plasma_tui_core::Approvals::default());
    // A provider hold keeps the run `running` and only sets the resume time.
    plasma_tui_core::update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(json!({
            "id": "evt_waiting",
            "type": "workflow.run.updated",
            "created": 3000.0,
            "data": { "run": {
                "id": "wfr_1",
                "sessionID": "ses_1",
                "workflow": "review",
                "source": "project",
                "status": "running",
                "currentStep": "step_b1",
                "waitingUntil": 720000,
                "time": { "created": 1000.0, "updated": 3000.0 }
            }}
        }))?)),
    );
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    let text = progress::plain(&line::line(&live, 5000.0, theme()));
    assert!(text.contains("waiting"));
    assert!(text.contains("resumes in 12m"), "{text}");

    let rows = plasma_tui_core::overlay::workflow_rows(&state);
    let detail = rows
        .first()
        .and_then(|row| row.detail.as_deref())
        .ok_or("expected a list row")?;
    assert!(detail.contains("resumes in 12m"), "{detail}");
    assert_eq!(
        rows.first().map(|row| row.state),
        Some(plasma_tui_core::RowState::Waiting),
        "a held run reads as waiting"
    );
    Ok(())
}

#[test]
fn a_running_run_with_a_held_task_shows_waiting_until_the_task_finishes() -> Test {
    let mut state = workflow_state()?;
    let task = |status: &str| -> Result<Msg, serde_json::Error> {
        Ok(Msg::Event(Box::new(serde_json::from_value(json!({
            "id": format!("evt_hold_{status}"),
            "type": "task.updated",
            "created": 3100.0,
            "data": { "task": {
                "id": "tsk_b2", "title": "Test", "parentID": "ses_1",
                "sessionID": "ses_child2", "status": status, "dependencies": [],
                "background": true, "agent": "verify",
                "workflow": { "runID": "wfr_1", "stepID": "step_b2" },
                "attempt": 1, "waitingUntil": 720000,
                "time": { "created": 1600.0, "updated": 3100.0, "started": 1600.0 }
            }}
        }))?)))
    };
    plasma_tui_core::update(&mut state, task("running")?);
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    let text = progress::plain(&line::line(&live, 5000.0, theme()));
    assert!(text.contains("waiting · resumes in 12m"), "{text}");
    plasma_tui_core::update(&mut state, task("completed")?);
    let live = state.workflow.live().ok_or("expected a live line")?.clone();
    assert_eq!(live.resume_at, None, "a finished task holds nothing");
    Ok(())
}

#[test]
fn the_approval_dialog_shows_phases_the_raw_script_and_the_answers() -> Test {
    let dialog = ApprovalDialog {
        session_id: "ses_1".to_string(),
        workflow: "review".to_string(),
        project: "/work/proj".to_string(),
        phases: vec![
            serde_json::from_value(json!({ "title": "Plan" }))?,
            serde_json::from_value(json!({ "title": "Build" }))?,
        ],
        script: Some("export default async (ctx) => {}\nawait ctx.phase(\"Plan\")".to_string()),
        script_error: None,
        digest: "0123456789abcdef".to_string(),
        scroll: 0,
    };
    let text = snapshot(&approve::dialog_lines(&dialog, 60, theme()), 60)?;
    assert!(text.contains("launch review"));
    assert!(text.contains("Plan"));
    assert!(text.contains("Build"));
    assert!(text.contains("script"));
    assert!(text.contains("ctx.phase"));
    assert!(text.contains("o once · a always · d deny"));
    Ok(())
}

#[test]
fn a_long_script_never_pushes_the_answers_out_of_the_dialog() -> Test {
    let mut state = plasma_tui_core::AppState::default();
    state
        .workflow
        .set_dialog(Some(plasma_tui_core::WorkflowDialog::Approval(
            ApprovalDialog {
                session_id: "ses_1".to_string(),
                workflow: "review".to_string(),
                project: "/work/proj".to_string(),
                phases: (0..6)
                    .map(|index| {
                        serde_json::from_value(json!({ "title": format!("Phase {index}") }))
                    })
                    .collect::<Result<_, _>>()?,
                script: Some((0..40).map(|index| format!("line {index}\n")).collect()),
                script_error: None,
                digest: "0123456789abcdef".to_string(),
                scroll: 0,
            },
        )));
    let view = plasma_tui::workflow::overlay(&state, 80, ROWS, theme()).ok_or("no overlay")?;
    let footer = view.footer.ok_or("the dialog has no pinned footer")?;
    assert_eq!(
        footer
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>(),
        "digest 01234567 · o once · a always · d deny · ↑↓ pgup pgdn scroll"
    );
    assert!(view.lines.len() <= usize::from(plasma_tui::overlays::OVERLAY_ROWS));
    Ok(())
}

fn temp_directory(label: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "plasma-tui-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

#[test]
fn launch_consent_is_stored_project_workflow_and_digest_at_0600() -> Test {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    let directory = temp_directory("state")?;
    let path = directory.join("state.json");
    let mut approvals = plasma_tui_core::Approvals::default();
    approvals.grant(
        "/work/proj",
        "review",
        &plasma_tui_core::script_digest("script"),
    );
    plasma_tui::state::save_to(&path, &approvals)?;
    #[cfg(unix)]
    assert_eq!(
        std::fs::metadata(&path)?.permissions().mode() & 0o777,
        0o600,
        "the state file is owner-only"
    );
    let text = std::fs::read_to_string(&path)?;
    assert!(text.contains("\"/work/proj\""));
    assert!(text.contains("\"review\""));
    assert!(text.contains(&plasma_tui_core::script_digest("script")));
    assert_eq!(plasma_tui::state::load_from(&path)?, approvals);
    std::fs::remove_dir_all(&directory)?;
    Ok(())
}

#[test]
fn a_ten_phase_launch_reaches_the_whole_script_and_keeps_the_digest() -> Test {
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
    let top = overlay_text(&state)?;
    assert!(
        top.contains("digest 01234567 · o once · a always · d deny"),
        "{top}"
    );
    for _ in 0..10 {
        scroll(&mut state, 10, 80, ROWS);
    }
    let bottom = overlay_text(&state)?;
    assert!(
        bottom.contains("script line 39"),
        "the last script line is reachable: {bottom}"
    );
    assert!(bottom.contains("digest 01234567"), "{bottom}");
    scroll(&mut state, -1, 80, ROWS);
    let back = overlay_text(&state)?;
    assert_ne!(
        back, bottom,
        "one step up moves the view after overscrolling"
    );
    for _ in 0..2 {
        scroll(&mut state, -10, 80, ROWS);
    }
    let Some(plasma_tui_core::WorkflowDialog::Approval(dialog)) = state.workflow.dialog() else {
        return Err("the dialog closed".into());
    };
    let max = plasma_tui::workflow::scroll_limit(&state, 80, ROWS, theme());
    assert!(max > 0 && dialog.scroll < max, "{} of {max}", dialog.scroll);
    Ok(())
}
