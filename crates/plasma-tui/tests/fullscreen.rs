//! The fullscreen transcript view: tail following, scroll pinning, the
//! wrapped-row cache, and the footer's live agent count.

mod common;

use common as fixture;
use plasma_protocol::{SessionMessage, TaskStatus};
use plasma_tui::runtime::{Screen, fullscreen_tail, render_screen, toggle_fold};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{Fold, Renderer};
use plasma_tui_core::{AppState, Msg, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::text::Line;
use serde_json::json;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const WIDTH: u16 = 80;
const ROWS: usize = 10;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn conversation(turns: usize) -> Vec<SessionMessage> {
    (0..turns)
        .flat_map(|turn| {
            let at = 1_000.0 + turn as f64 * 10.0;
            [
                fixture::user(&format!("msg_u{turn}"), &format!("question {turn}"), at),
                fixture::assistant(
                    &format!("msg_a{turn}"),
                    at + 1.0,
                    at + 2.0,
                    vec![fixture::text(&format!("answer {turn}"))],
                ),
            ]
        })
        .collect()
}

fn view(renderer: &mut Renderer, state: &mut AppState) -> Vec<String> {
    fullscreen_tail(renderer, state, 5_000.0, WIDTH, ROWS, theme())
        .lines
        .iter()
        .map(text)
        .collect()
}

#[test]
fn the_view_follows_the_newest_rows() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(12));
    let mut renderer = Renderer::new(theme());
    let rows = view(&mut renderer, &mut state);
    assert_eq!(rows.len(), ROWS);
    assert!(
        rows.iter()
            .rev()
            .take(3)
            .any(|row| row.contains("answer 11")),
        "{rows:?}"
    );
    assert!(!rows.iter().any(|row| row.contains("question 0")));
    Ok(())
}

#[test]
fn a_scrolled_view_stays_put_while_output_arrives() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(12));
    let mut renderer = Renderer::new(theme());
    view(&mut renderer, &mut state);
    update(&mut state, Msg::ScrollTranscript { delta: -12 });
    let scrolled = view(&mut renderer, &mut state);
    assert!(!scrolled.iter().any(|row| row.contains("answer 11")));

    fixture::load(&mut state, conversation(14));
    assert_eq!(view(&mut renderer, &mut state), scrolled);
    assert!(!state.scroll.following());

    update(&mut state, Msg::FollowTranscript);
    let latest = view(&mut renderer, &mut state);
    assert!(
        latest.iter().any(|row| row.contains("answer 13")),
        "{latest:?}"
    );
    Ok(())
}

#[test]
fn a_scrolled_view_stays_put_when_the_window_would_trim_above_it() -> Test {
    let mut state = fixture::ready();
    // 400 messages: the most the window keeps before it trims.
    fixture::load(&mut state, conversation(200));
    let mut renderer = Renderer::new(theme());
    view(&mut renderer, &mut state);
    update(&mut state, Msg::ScrollTranscript { delta: -30 });
    let scrolled = view(&mut renderer, &mut state);

    fixture::load(&mut state, conversation(201));
    assert_eq!(
        state.transcript.len("ses_1"),
        402,
        "nothing is trimmed above a scrolled view"
    );
    assert_eq!(view(&mut renderer, &mut state), scrolled);

    update(&mut state, Msg::FollowTranscript);
    assert_eq!(state.transcript.holds("ses_1"), 0);
    assert_eq!(
        state.transcript.len("ses_1"),
        plasma_tui_core::MESSAGE_WINDOW,
        "following again resumes trimming"
    );
    let latest = view(&mut renderer, &mut state);
    assert!(
        latest.iter().any(|row| row.contains("answer 200")),
        "{latest:?}"
    );
    Ok(())
}

#[test]
fn the_top_of_the_transcript_is_reachable() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(12));
    let mut renderer = Renderer::new(theme());
    view(&mut renderer, &mut state);
    update(&mut state, Msg::ScrollTranscript { delta: -10_000 });
    let rows = view(&mut renderer, &mut state);
    assert!(rows[0].contains("question 0"), "{rows:?}");
    Ok(())
}

#[test]
fn unchanged_items_reuse_their_wrapped_rows() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, conversation(12));
    let mut renderer = Renderer::new(theme());
    view(&mut renderer, &mut state);
    let first = renderer.wraps();
    assert!(first > 0);
    view(&mut renderer, &mut state);
    assert_eq!(
        renderer.wraps(),
        first,
        "a second frame wraps nothing again"
    );
    // A new width rewraps every item once.
    fullscreen_tail(&mut renderer, &mut state, 5_000.0, 60, ROWS, theme());
    assert_eq!(renderer.wraps(), first * 2);
    Ok(())
}

#[test]
fn the_footer_counts_only_running_children() {
    let mut state = fixture::ready();
    // A loaded child summary is idle until its next read; the task is current.
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 1_000.0))),
    );
    let tasks = |first: TaskStatus, second: TaskStatus| Msg::TasksLoaded {
        session_id: "ses_1".to_string(),
        tasks: vec![
            fixture::task(
                "task_a", "ses_1", "ses_a", "research", first, 1_000.0, 1_000.0,
            ),
            fixture::task(
                "task_b", "ses_1", "ses_b", "explore", second, 1_000.0, 1_000.0,
            ),
        ],
    };
    update(&mut state, tasks(TaskStatus::Running, TaskStatus::Running));
    assert_eq!(plasma_tui::agents::panel(&state).running(), 2);
    update(
        &mut state,
        tasks(TaskStatus::Completed, TaskStatus::Running),
    );
    assert_eq!(plasma_tui::agents::panel(&state).running(), 1);
    update(&mut state, tasks(TaskStatus::Completed, TaskStatus::Failed));
    assert_eq!(plasma_tui::agents::panel(&state).running(), 0);
}

#[test]
fn the_footer_and_the_agents_panel_count_the_same_agents() {
    let mut state = fixture::ready();
    // A running child summary without a task record is not a listed agent.
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session(
            "ses_orphan",
            Some("ses_1"),
            1_000.0,
        ))),
    );
    state
        .sessions
        .set_status("ses_orphan", plasma_tui_core::SessionStatus::Running);
    // A running task that has no child session yet is.
    let mut task = fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        "research",
        TaskStatus::Running,
        1_000.0,
        1_000.0,
    );
    task.session_id = None;
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![task],
        },
    );
    let panel = plasma_tui::agents::panel(&state);
    assert_eq!(panel.running(), 1);
    assert_eq!(plasma_tui::agents::panel(&state).running(), 1);
}

#[test]
fn leaving_for_a_new_session_records_home_instead_of_the_old_session()
-> Result<(), Box<dyn std::error::Error>> {
    use plasma_tui::runtime::{Trail, reload_state};
    use plasma_tui::wiring::{ReloadState, write_reload_state};
    let mut state = fixture::ready();
    let mut trail = Trail::default();
    trail.enter(Some("ses_1"), "ses_child");
    assert_eq!(
        reload_state(&state, &trail),
        Some(ReloadState::session("ses_1"))
    );
    let file = std::env::temp_dir().join(format!("plasma-home-{}", std::process::id()));
    write_reload_state(&file, reload_state(&state, &trail).as_ref())?;

    state.composer.set_draft("/new".to_string());
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.active_session(), None);
    assert_eq!(
        reload_state(&state, &trail),
        None,
        "neither a session nor a directory is known yet"
    );
    write_reload_state(&file, reload_state(&state, &trail).as_ref())?;
    assert!(!file.exists(), "the old session is no longer recorded");

    update(
        &mut state,
        Msg::LocationLoaded(Box::new(serde_json::from_value(serde_json::json!({
            "directory": "/work/proj",
            "project": { "id": "prj_1", "directory": "/work/proj", "canonical": "/work/proj" }
        }))?)),
    );
    write_reload_state(&file, reload_state(&state, &trail).as_ref())?;
    let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    std::fs::remove_file(&file)?;
    assert_eq!(
        written,
        serde_json::json!({
            "intent": { "type": "home", "location": { "directory": "/work/proj" } },
            "startup": { "routeConsumed": true, "promptConsumed": true }
        })
    );
    Ok(())
}

#[test]
fn a_reload_records_the_parent_and_not_a_drilled_child() {
    use plasma_tui::runtime::{Trail, reload_session};
    let mut state = fixture::ready();
    let trail = Trail::default();
    assert_eq!(reload_session(&state, &trail), Some("ses_1"));
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 1_000.0))),
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_a".to_string(),
        },
    );
    assert_eq!(state.active_session(), Some("ses_a"));
    assert_eq!(
        reload_session(&state, &trail),
        Some("ses_1"),
        "a known child resolves to its parent"
    );
    let mut trail = Trail::default();
    trail.enter(Some("ses_root"), "ses_unknown_child");
    assert_eq!(reload_session(&state, &trail), Some("ses_root"));
}

#[test]
fn running_agents_draw_in_one_tree_finished_ones_leave_and_the_focused_one_is_marked() {
    let mut state = fixture::ready();
    let task = |id: &str, parent: &str, session: &str, title: &str, status, at: f64| {
        fixture::task(id, parent, session, title, status, at, at)
    };
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![
                task(
                    "task_0",
                    "ses_1",
                    "ses_0",
                    "setup",
                    TaskStatus::Completed,
                    500.0,
                ),
                task(
                    "task_a",
                    "ses_1",
                    "ses_a",
                    "research",
                    TaskStatus::Running,
                    1_000.0,
                ),
                task(
                    "task_b",
                    "ses_1",
                    "ses_b",
                    "review",
                    TaskStatus::Running,
                    2_000.0,
                ),
            ],
        },
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_a".to_string(),
            tasks: vec![
                task(
                    "task_c",
                    "ses_a",
                    "ses_c",
                    "read docs",
                    TaskStatus::Failed,
                    1_100.0,
                ),
                task(
                    "task_d",
                    "ses_a",
                    "ses_d",
                    "grep code",
                    TaskStatus::Running,
                    1_200.0,
                ),
            ],
        },
    );
    let panel = plasma_tui::agents::panel(&state);
    let titles: Vec<&str> = panel
        .agents
        .iter()
        .map(|agent| agent.title.as_str())
        .collect();
    assert_eq!(
        titles,
        ["research", "grep code", "review"],
        "the finished setup and the failed read docs leave the panel"
    );
    assert_eq!(panel.running(), 3);
    assert_eq!(panel.agents[1].session_id.as_deref(), Some("ses_d"));

    let lines: Vec<String> = plasma_tui::agents::panel_lines(&panel, None, 5_000.0, 120, theme())
        .iter()
        .map(text)
        .collect();
    assert!(lines[1].contains("research"), "{lines:#?}");
    assert!(lines[2].starts_with("    └─ "), "{lines:#?}");
    assert!(lines[3].contains("review"), "{lines:#?}");
    assert!(lines[4].ends_with("↓ select"), "{lines:#?}");

    let focused: Vec<String> =
        plasma_tui::agents::panel_lines(&panel, Some(1), 5_000.0, 120, theme())
            .iter()
            .map(text)
            .collect();
    assert!(
        focused[0].is_empty(),
        "a blank row keeps the panel off the composer"
    );
    assert!(focused[2].starts_with("› "), "{focused:#?}");
    assert!(!focused[1].starts_with("› "), "{focused:#?}");
    assert!(focused[4].contains("enter open"), "{focused:#?}");
}

#[test]
fn a_long_tree_shows_the_newest_running_agents_and_scrolls_to_the_focus() {
    let mut state = fixture::ready();
    let tasks = (0..9)
        .map(|index| {
            let at = 1_000.0 + f64::from(index);
            let status = if index == 0 {
                TaskStatus::Completed
            } else {
                TaskStatus::Running
            };
            fixture::task(
                &format!("task_{index}"),
                "ses_1",
                &format!("ses_{index}"),
                &format!("job {index}"),
                status,
                at,
                at,
            )
        })
        .collect();
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks,
        },
    );
    let panel = plasma_tui::agents::panel(&state);
    assert_eq!(panel.agents.len(), 8, "the finished job 0 leaves the panel");
    assert_eq!(plasma_tui::agents::window(&panel, None), 3..8);
    let lines: Vec<String> = plasma_tui::agents::panel_lines(&panel, None, 5_000.0, 120, theme())
        .iter()
        .map(text)
        .collect();
    assert!(lines[5].contains("job 8"), "{lines:#?}");
    assert!(lines[6].starts_with("  +3 more"), "{lines:#?}");
    assert_eq!(plasma_tui::agents::window(&panel, Some(1)), 1..6);
    assert_eq!(plasma_tui::agents::window(&panel, Some(5)), 3..8);
}

#[test]
fn a_waiting_agent_shows_it_needs_the_operator() {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![fixture::task(
                "task_1",
                "ses_1",
                "ses_child",
                "ask first",
                TaskStatus::Waiting,
                1_000.0,
                1_000.0,
            )],
        },
    );
    let panel = plasma_tui::agents::panel(&state);
    let lines: Vec<String> = plasma_tui::agents::panel_lines(&panel, None, 1_005.0, 120, theme())
        .iter()
        .map(text)
        .collect();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("ask first") && line.contains("needs you")),
        "{lines:#?}"
    );
    assert_eq!(
        plasma_tui::transcript::newest_child(&state).as_deref(),
        Some("ses_child")
    );
}

#[test]
fn a_click_on_a_drawn_call_expands_it_under_the_pointer() -> Test {
    let mut state = fixture::ready();
    let output = (1..=12)
        .map(|line| format!("out {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut messages = conversation(6);
    messages.push(fixture::assistant(
        "msg_run",
        2_000.0,
        2_100.0,
        vec![
            fixture::tool_completed(
                "call_x",
                "bash",
                json!({ "command": "make check" }),
                &output,
                2_000.0,
                2_010.0,
            ),
            fixture::text("done"),
        ],
    ));
    fixture::load(&mut state, messages);
    let mut renderer = Renderer::new(theme());
    renderer.set_clickable(true);
    let tail = fullscreen_tail(&mut renderer, &mut state, 5_000.0, WIDTH, ROWS, theme());
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 16))?;
    let screen = Screen {
        tail: tail.lines.clone(),
        prompt: vec![Line::from("›")],
        ..Screen::default()
    };
    terminal.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buffer = terminal.backend().buffer();
    let drawn = |y: u16| {
        (0..WIDTH)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
    };
    let row = (0..16)
        .find(|y| drawn(*y).contains("make check"))
        .ok_or("the call row is drawn")?;
    let fold = tail.targets[usize::from(row)]
        .clone()
        .ok_or("the drawn call row is clickable")?;
    assert_eq!(fold, Fold::Call("call_x".to_string()));
    assert!(
        !drawn(row + 4).contains("out 4"),
        "collapsed shows three lines"
    );

    toggle_fold(
        &mut renderer,
        &mut state,
        fold.clone(),
        5_000.0,
        WIDTH,
        ROWS,
        theme(),
    );
    let open = view(&mut renderer, &mut state);
    assert!(
        open[usize::from(row)].contains("make check"),
        "the clicked row stays under the pointer: {open:?}"
    );
    assert!(open[usize::from(row) + 4].contains("out 4"), "{open:?}");
    assert!(!state.scroll.following(), "the view holds its rows");

    toggle_fold(
        &mut renderer,
        &mut state,
        fold,
        5_000.0,
        WIDTH,
        ROWS,
        theme(),
    );
    let closed = view(&mut renderer, &mut state);
    assert!(
        closed[usize::from(row)].contains("make check"),
        "{closed:?}"
    );
    assert!(
        !closed.iter().any(|line| line.contains("out 4")),
        "{closed:?}"
    );
    Ok(())
}
