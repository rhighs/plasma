mod common;

use common as fixture;
use plasma_protocol::{SessionMessage, TaskStatus};
use plasma_tui::layout;
use plasma_tui::runtime::{Screen, fullscreen_tail, output_grew, render_screen, toggle_expand_all};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{AppState, Msg, Overlay, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::text::Line;
use serde_json::json;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const WIDTH: u16 = 80;
const ROWS: usize = 10;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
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
    fullscreen_tail(renderer, state, 5_000.0, WIDTH, ROWS)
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
    update(&mut state, Msg::ScrollTranscript { delta: -10_000 });
    let rows = view(&mut renderer, &mut state);
    assert!(
        rows[0].contains("question 0"),
        "the first question is reachable: {rows:?}"
    );
    Ok(())
}

#[test]
fn a_scrolled_view_stays_put_when_the_window_would_trim_above_it() -> Test {
    let mut state = fixture::ready();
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
    assert!(!state.scroll.following());

    update(&mut state, Msg::FollowTranscript);
    assert_eq!(
        state.transcript.len("ses_1"),
        402,
        "following again never trims"
    );
    let latest = view(&mut renderer, &mut state);
    assert!(latest.iter().any(|row| row.contains("answer 200")));
    Ok(())
}

#[test]
fn resizing_history_keeps_the_first_visible_word_in_view() -> Test {
    let mut state = fixture::ready();
    let words = (0..160)
        .map(|n| format!("word{n:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    fixture::load(
        &mut state,
        vec![
            fixture::user("before", &words, 1.0),
            fixture::user("reading", &words.replace("word", "read"), 2.0),
            fixture::user("after", &words, 3.0),
        ],
    );
    let mut renderer = Renderer::new(theme());
    let wide = fullscreen_tail(&mut renderer, &mut state, 5_000.0, WIDTH, 200);
    let row = wide
        .lines
        .iter()
        .position(|l| text(l).contains("read082"))
        .ok_or("reading row")?;
    view(&mut renderer, &mut state);
    state.scroll.jump_to(row);
    let old_line = view(&mut renderer, &mut state).remove(0);
    let first = old_line.split_whitespace().next().ok_or("first word")?;
    assert!(first.starts_with("read"), "{old_line}");
    for width in [39, 57, 31, WIDTH] {
        let tail = fullscreen_tail(&mut renderer, &mut state, 5_000.0, width, ROWS);
        let line = text(&tail.lines[0]);
        assert!(
            line.contains(first),
            "width {width}: {old_line:?} became {line:?}"
        );
        assert!(!state.scroll.following());
    }
    state.scroll.scroll(-3);
    let moved_line = view(&mut renderer, &mut state).remove(0);
    let moved = moved_line
        .split_whitespace()
        .next()
        .ok_or("new first word")?;
    assert_ne!(moved, first);
    let tail = fullscreen_tail(&mut renderer, &mut state, 5_000.0, 31, ROWS);
    assert!(text(&tail.lines[0]).contains(moved));
    state.scroll.follow();
    for width in [WIDTH, 31] {
        let tail = fullscreen_tail(&mut renderer, &mut state, 5_000.0, width, ROWS);
        assert!(
            tail.lines
                .last()
                .is_some_and(|l| text(l).contains("word159"))
        );
        assert!(state.scroll.following());
    }
    Ok(())
}

#[test]
fn collapsing_tool_output_keeps_the_first_visible_word_in_view() -> Test {
    let mut state = fixture::ready();
    let words = (0..160)
        .map(|n| format!("read{n:03}"))
        .collect::<Vec<_>>()
        .join(" ");
    let output = (1..=30)
        .map(|n| format!("out {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let run = |id: &str, at: f64| {
        fixture::assistant(
            id,
            at,
            at + 1.0,
            vec![fixture::tool_completed(
                &format!("call_{id}"),
                "bash",
                json!({ "command": "make check" }),
                &output,
                at,
                at + 0.5,
            )],
        )
    };
    let mut messages = conversation(4);
    messages.push(run("msg_above", 1_100.0));
    messages.push(fixture::user("reading", &words, 1_200.0));
    messages.push(run("msg_below", 1_300.0));
    messages.extend((0..4).map(|n| {
        fixture::assistant(
            &format!("after_{n}"),
            1_400.0 + f64::from(n),
            1_400.5 + f64::from(n),
            vec![fixture::text(&format!("after {n}"))],
        )
    }));
    fixture::load(&mut state, messages);
    let mut renderer = Renderer::new(theme());
    view(&mut renderer, &mut state);
    toggle_expand_all(&mut renderer, &mut state, 5_000.0, WIDTH, ROWS);
    let tall = fullscreen_tail(&mut renderer, &mut state, 5_000.0, WIDTH, 2_000);
    let row = tall
        .lines
        .iter()
        .position(|l| text(l).contains("read082"))
        .ok_or("reading row")?;
    view(&mut renderer, &mut state);
    state.scroll.jump_to(row);
    let old_line = view(&mut renderer, &mut state).remove(0);
    let first = old_line.split_whitespace().next().ok_or("first word")?;
    assert!(first.starts_with("read"), "{old_line}");

    toggle_expand_all(&mut renderer, &mut state, 5_000.0, WIDTH, ROWS);
    let collapsed = view(&mut renderer, &mut state);
    assert!(
        collapsed[0].contains(first),
        "{old_line:?} became {collapsed:?}"
    );
    assert!(!state.scroll.following());

    let tail = fullscreen_tail(&mut renderer, &mut state, 5_000.0, 39, ROWS);
    let line = text(&tail.lines[0]);
    assert!(line.contains(first), "{old_line:?} became {line:?}");
    assert!(!state.scroll.following());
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
    fullscreen_tail(&mut renderer, &mut state, 5_000.0, 60, ROWS);
    assert_eq!(renderer.wraps(), first * 2);
    Ok(())
}

#[test]
fn the_footer_counts_only_running_children() {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 1_000.0))),
    );
    let pair = |a, b| {
        tasks(
            "ses_1",
            &[
                ("ses_a", "research", a, 1_000.0),
                ("ses_b", "explore", b, 1_000.0),
            ],
        )
    };
    update(&mut state, pair(TaskStatus::Running, TaskStatus::Running));
    assert_eq!(plasma_tui::agents::panel(&state).running(), 2);
    update(&mut state, pair(TaskStatus::Completed, TaskStatus::Failed));
    assert_eq!(plasma_tui::agents::panel(&state).running(), 0);
}

fn tasks(session: &str, specs: &[(&str, &str, TaskStatus, f64)]) -> Msg {
    Msg::TasksLoaded {
        session_id: session.to_string(),
        tasks: specs
            .iter()
            .map(|(child, title, status, at)| {
                fixture::task(
                    &format!("task_{child}"),
                    session,
                    child,
                    title,
                    *status,
                    *at,
                    *at,
                )
            })
            .collect(),
    }
}

fn panel_text(panel: &plasma_tui::agents::AgentPanel, focus: Option<usize>) -> Vec<String> {
    plasma_tui::agents::panel_lines(panel, focus, None, 10, 5_000.0, 120, theme())
        .iter()
        .map(text)
        .collect()
}

#[test]
fn running_agents_draw_in_one_tree_finished_ones_leave_and_the_focused_one_is_marked() {
    let mut state = fixture::ready();
    update(
        &mut state,
        tasks(
            "ses_1",
            &[
                ("ses_0", "setup", TaskStatus::Completed, 500.0),
                ("ses_a", "research", TaskStatus::Running, 1_000.0),
                ("ses_b", "review", TaskStatus::Running, 2_000.0),
            ],
        ),
    );
    update(
        &mut state,
        tasks(
            "ses_a",
            &[
                ("ses_c", "read docs", TaskStatus::Failed, 1_100.0),
                ("ses_d", "grep code", TaskStatus::Running, 1_200.0),
            ],
        ),
    );
    let panel = plasma_tui::agents::panel(&state);
    let titles: Vec<&str> = panel
        .agents
        .iter()
        .map(|agent| agent.title.as_str())
        .collect();
    assert_eq!(titles, ["", "research", "grep code", "review"]);
    assert_eq!(panel.agents[0].name, "main");
    assert!(panel.agents[0].current);
    assert_eq!(panel.running(), 3);

    let lines = panel_text(&panel, None);
    assert!(lines[0].starts_with(theme().arrow()), "{lines:#?}");
    assert!(!lines[0].contains("ses_1"), "{lines:#?}");
    assert!(
        lines[2].contains("└─") && lines[2].contains("grep code"),
        "{lines:#?}"
    );
    let focused = panel_text(&panel, Some(2));
    assert!(
        focused[0].starts_with("  "),
        "focus moves the single arrow off current row: {focused:#?}"
    );
    assert!(
        focused[2].starts_with(theme().arrow()),
        "focused row gets the single arrow: {focused:#?}"
    );
    assert!(
        !focused[2].starts_with(theme().bullet()),
        "no duplicated bullet focus marker: {focused:#?}"
    );
}

#[test]
fn opening_children_keeps_main_siblings_and_the_current_session_visible() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        tasks(
            "ses_1",
            &[
                ("ses_a", "research", TaskStatus::Running, 1_000.0),
                ("ses_b", "review", TaskStatus::Running, 2_000.0),
            ],
        ),
    );
    update(
        &mut state,
        tasks(
            "ses_a",
            &[("ses_c", "read docs", TaskStatus::Running, 1_100.0)],
        ),
    );
    for active in ["ses_1", "ses_a", "ses_c", "ses_1"] {
        update(
            &mut state,
            Msg::SelectSession {
                session_id: active.to_string(),
            },
        );
        let panel = plasma_tui::agents::panel(&state);
        assert_eq!(
            panel
                .agents
                .iter()
                .filter_map(|agent| agent.session_id.as_deref())
                .collect::<Vec<_>>(),
            ["ses_1", "ses_a", "ses_c", "ses_b"]
        );
        assert_eq!(panel.agents.iter().filter(|agent| agent.current).count(), 1);
        assert_eq!(
            panel
                .agents
                .iter()
                .find(|agent| agent.current)
                .and_then(|agent| agent.session_id.as_deref()),
            Some(active)
        );
        for color in [
            ColorTier::TrueColor,
            ColorTier::Ansi256,
            ColorTier::Ansi16,
            ColorTier::Mono,
        ] {
            for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                let theme = Theme::new(color, glyph);
                let lines =
                    plasma_tui::agents::panel_lines(&panel, None, None, 10, 5_000.0, 120, theme);
                let current = &panel
                    .agents
                    .iter()
                    .filter(|agent| agent.current)
                    .collect::<Vec<_>>()[0];
                assert!(
                    lines.iter().any(|line| {
                        let rendered = text(line);
                        rendered.contains(&format!("{} ", theme.arrow()))
                            && rendered.contains(&current.name)
                            && if current.status == plasma_protocol::TaskStatus::Running {
                                line.spans.iter().any(|span| {
                                    span.style
                                        .add_modifier
                                        .contains(ratatui::style::Modifier::BOLD)
                                })
                            } else {
                                line.spans.iter().any(|span| {
                                    span.content == current.name
                                        && span.style
                                            == theme
                                                .style(plasma_tui::theme::TextRole::Prompt)
                                                .add_modifier(ratatui::style::Modifier::BOLD)
                                })
                            }
                    }),
                    "{lines:?}"
                );
                assert!(lines.iter().all(|line| !text(line).contains("(current)")));
                for focus in [None, Some(usize::MAX)]
                    .into_iter()
                    .chain((0..panel.agents.len()).map(Some))
                {
                    let valid_focus = focus.filter(|f| *f < panel.agents.len());
                    let lines = plasma_tui::agents::panel_lines(
                        &panel, focus, None, 10, 5_000.0, 120, theme,
                    );
                    for (index, line) in lines.iter().take(panel.agents.len()).enumerate() {
                        let expected_arrow = match valid_focus {
                            Some(f) => index == f,
                            None => panel.agents[index].current,
                        };
                        assert_eq!(
                            text(line).starts_with(&format!("{} ", theme.arrow())),
                            expected_arrow,
                            "{active} {color:?} {glyph:?} {focus:?}: {lines:?}"
                        );
                    }
                }
                assert!(lines.iter().any(|line| text(line).contains("main")));
                assert!(lines.iter().any(|line| text(line).contains("review")));
                for height in [12, 24] {
                    let mut terminal = Terminal::new(TestBackend::new(80, height))?;
                    let screen = Screen {
                        prompt: vec![Line::from("> prompt")],
                        agents: plasma_tui::agents::panel_lines(
                            &panel, None, None, 10, 5_000.0, 80, theme,
                        ),
                        ..Screen::default()
                    };
                    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
                    let buffer = terminal.backend().buffer();
                    let rows: Vec<String> = (0..height)
                        .map(|y| (0..80).map(|x| buffer[(x, y)].symbol()).collect())
                        .collect();
                    let prompt = rows.iter().position(|row| row.contains("> prompt"));
                    let main = rows.iter().position(|row| row.contains("main"));
                    let research = rows.iter().position(|row| row.contains("research"));
                    let review = rows.iter().position(|row| row.contains("review"));
                    assert!(
                        matches!((prompt, main, research, review),
                            (Some(prompt), Some(main), Some(research), Some(review))
                                if prompt < main && main < research && research < review),
                        "{rows:#?}"
                    );
                    let selected = rows.iter().position(|row| row.contains(&current.name));
                    assert!(
                        rows[selected.ok_or("current agent missing")?]
                            .starts_with(&format!("{} ", theme.arrow()))
                    );
                }
            }
        }
    }
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 1_000.0))),
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_c", Some("ses_a"), 1_100.0))),
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_c".to_string(),
        },
    );
    update(
        &mut state,
        tasks(
            "ses_a",
            &[("ses_c", "read docs", TaskStatus::Completed, 1_100.0)],
        ),
    );
    let panel = plasma_tui::agents::panel(&state);
    assert_eq!(panel.agents.len(), 4);
    assert!(
        panel.agents[2].current,
        "a viewed child stays visible after finishing"
    );
    assert!(
        panel_text(&panel, None)
            .iter()
            .any(|line| line.contains("read docs"))
    );
    assert!(
        panel_text(&panel, None)
            .iter()
            .all(|line| !line.contains("(current)"))
    );
    Ok(())
}

#[test]
fn a_long_tree_shows_the_newest_running_agents_and_scrolls_to_the_focus() {
    let mut state = fixture::ready();
    let specs: Vec<(String, String, TaskStatus, f64)> = (0..9)
        .map(|index| {
            let status = if index == 0 {
                TaskStatus::Completed
            } else {
                TaskStatus::Running
            };
            (
                format!("ses_{index}"),
                format!("job {index}"),
                status,
                1_000.0 + f64::from(index),
            )
        })
        .collect();
    let specs: Vec<(&str, &str, TaskStatus, f64)> = specs
        .iter()
        .map(|(s, t, st, at)| (s.as_str(), t.as_str(), *st, *at))
        .collect();
    update(&mut state, tasks("ses_1", &specs));
    let panel = plasma_tui::agents::panel(&state);
    assert_eq!(
        panel.agents.len(),
        9,
        "main stays and finished job 0 leaves"
    );
    assert_eq!(plasma_tui::agents::window(&panel, None, None, 8, 120), 2..9);
    assert!(
        plasma_tui::agents::panel_lines(&panel, None, None, 8, 5000.0, 120, theme())
            .iter()
            .any(|line| line.to_string().contains("+2 more"))
    );
    assert_eq!(
        plasma_tui::agents::window(&panel, Some(0), None, 8, 120),
        0..7
    );
    assert_eq!(
        plasma_tui::agents::window(&panel, None, Some(0), 8, 120),
        0..7
    );
    assert_eq!(
        plasma_tui::agents::window(&panel, None, Some(usize::MAX), 8, 120),
        2..9
    );
    assert_eq!(
        plasma_tui::agents::window(&panel, Some(0), Some(usize::MAX), 8, 120),
        0..7,
        "focused row shifts stateful scroll minimally into view"
    );
    let lines = plasma_tui::agents::panel_lines(&panel, None, Some(0), 10, 5_000.0, 120, theme());
    assert!(lines[0].to_string().contains("main"));
}

#[test]
fn a_waiting_agent_shows_it_needs_the_operator() {
    let mut state = fixture::ready();
    update(
        &mut state,
        tasks(
            "ses_1",
            &[("ses_child", "ask first", TaskStatus::Waiting, 1_000.0)],
        ),
    );
    let panel = plasma_tui::agents::panel(&state);
    assert!(
        panel_text(&panel, None)
            .iter()
            .any(|line| line.contains("ask first") && line.contains("needs you"))
    );
    assert_eq!(
        plasma_tui::transcript::newest_child(&state).as_deref(),
        Some("ses_child")
    );
}

#[test]
fn expand_all_toggles_drawn_call_output_and_keeps_scroll_valid() -> Test {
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
    let tail = fullscreen_tail(&mut renderer, &mut state, 5_000.0, WIDTH, ROWS);
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 16))?;
    let screen = Screen {
        tail: tail.lines.clone(),
        prompt: vec![Line::from("›")],
        ..Screen::default()
    };
    terminal.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buf = terminal.backend().buffer();
    let drawn = |y: u16| (0..WIDTH).map(|x| buf[(x, y)].symbol()).collect::<String>();
    let row = (0..16)
        .find(|y| drawn(*y).contains("make check"))
        .ok_or("the call row is drawn")?;

    toggle_expand_all(&mut renderer, &mut state, 5_000.0, WIDTH, ROWS);
    let open = view(&mut renderer, &mut state);
    assert!(open[usize::from(row)].contains("make check"), "{open:?}");
    assert!(open[usize::from(row) + 4].contains("out 4"), "{open:?}");
    assert!(!state.scroll.following());

    toggle_expand_all(&mut renderer, &mut state, 5_000.0, WIDTH, ROWS);
    let closed = view(&mut renderer, &mut state);
    assert!(
        !closed.iter().any(|line| line.contains("out 4")),
        "{closed:?}"
    );
    Ok(())
}

fn failed_calls(outputs: &[usize]) -> AppState {
    let mut state = fixture::ready();
    let messages = outputs
        .iter()
        .enumerate()
        .flat_map(|(n, lines)| {
            let at = 1_000.0 + n as f64 * 10.0;
            let output = (1..=*lines)
                .map(|line| format!("call {n} line {line}"))
                .collect::<Vec<_>>()
                .join("\n");
            [
                fixture::user(&format!("msg_u{n}"), &format!("question {n}"), at),
                fixture::assistant(
                    &format!("msg_a{n}"),
                    at + 1.0,
                    at + 3.0,
                    vec![
                        fixture::tool_with_facts(
                            &format!("call_{n}"),
                            "shell",
                            json!({ "command": format!("make step{n}") }),
                            false,
                            &format!("{output}\nExit code: 3"),
                            json!({ "exit": 3 }),
                        ),
                        fixture::text("Done."),
                    ],
                ),
            ]
        })
        .collect();
    fixture::load(&mut state, messages);
    state
}

#[test]
fn expanding_at_the_bottom_shows_the_newest_call_and_folding_returns_to_the_bottom() {
    for (outputs, follows) in [([3, 3, 3, 3], true), ([3, 3, 3, 40], false)] {
        let mut state = failed_calls(&outputs);
        let mut renderer = Renderer::new(theme());
        renderer.set_compact(true);
        let draw = |renderer: &mut Renderer, state: &mut AppState, width: u16| {
            let tail = fullscreen_tail(renderer, state, 5_000.0, width, 18);
            tail.lines.iter().map(text).collect::<Vec<_>>()
        };
        let folded = draw(&mut renderer, &mut state, 90);

        toggle_expand_all(&mut renderer, &mut state, 5_000.0, 90, 18);
        let open = draw(&mut renderer, &mut state, 90);
        let header = open.iter().position(|row| row.contains("$ make step3"));
        assert!(header.is_some(), "{open:#?}");
        assert!(
            open.iter().any(|row| row.contains("call 3 line 3")),
            "{open:#?}"
        );
        assert_eq!(state.scroll.following(), follows);
        assert!(follows || header == Some(0), "{open:#?}");

        draw(&mut renderer, &mut state, 60);
        toggle_expand_all(&mut renderer, &mut state, 5_000.0, 60, 18);
        assert!(state.scroll.following());
        assert_eq!(draw(&mut renderer, &mut state, 90), folded);
    }
}

#[test]
fn expanding_while_the_newest_call_is_off_screen_stays_at_the_bottom() {
    let mut state = fixture::ready();
    let mut messages = vec![fixture::assistant(
        "msg_call",
        900.0,
        950.0,
        vec![fixture::tool_with_facts(
            "call_x",
            "shell",
            json!({ "command": "make check" }),
            false,
            "one\ntwo\nthree\nExit code: 3",
            json!({ "exit": 3 }),
        )],
    )];
    messages.extend(conversation(12));
    fixture::load(&mut state, messages);
    let mut renderer = Renderer::new(theme());
    renderer.set_compact(true);
    let folded = view(&mut renderer, &mut state);
    toggle_expand_all(&mut renderer, &mut state, 5_000.0, WIDTH, ROWS);
    assert_eq!(view(&mut renderer, &mut state), folded);
    assert!(state.scroll.following());
}

#[test]
fn only_growth_at_the_same_width_and_fold_state_is_new_output() {
    let mut renderer = Renderer::new(theme());
    let folded = renderer.folds();
    renderer.set_expand_all(true);
    let open = renderer.folds();
    assert!(!output_grew((90, folded, 20), (90, open, 40)));
    assert!(!output_grew((90, open, 20), (60, open, 40)));
    assert!(!output_grew((90, open, 40), (90, open, 40)));
    assert!(output_grew((90, open, 40), (90, open, 41)));
}

#[test]
fn latest_rule_fits_tiny_layouts_in_every_tier() {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            for width in 0..=100 {
                for below in [1, 37, usize::MAX] {
                    let line = layout::latest_rule(below, width, theme);
                    assert!(line.width() <= usize::from(width));
                }
            }
            let text = layout::latest_rule(37, 100, theme).to_string();
            assert!(text.contains("37 rows below"));
            assert!(text.contains("latest (end)"));
        }
    }
}

#[test]
fn palette_latest_preserves_draft_selection_and_does_not_reemit_inline_history() -> Test {
    use plasma_tui_core::transcript::{MessageKind, TranscriptMessage};
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "s1".into(),
        },
    );
    state.transcript.replace_messages(
        "s1",
        vec![TranscriptMessage {
            id: "m1".into(),
            created: 1.0,
            local: false,
            revision: 0,
            kind: MessageKind::User {
                text: "retained output".into(),
            },
        }],
        None,
        0,
    );
    let mut renderer = Renderer::new(theme);
    let blocks = state.blocks();
    renderer.mark_committed(
        &blocks
            .iter()
            .map(|block| block.id.clone())
            .collect::<Vec<_>>(),
    );
    state.composer.set_draft("unfinished draft");

    for overlay in [Overlay::Palette, Overlay::Help] {
        state.scroll.measure(100, 8);
        state.scroll.scroll(-20);
        state.catalog.commands.loaded = true;
        update(&mut state, Msg::PushOverlay { overlay });
        update(
            &mut state,
            Msg::OverlayFilter {
                filter: "latest".into(),
            },
        );
        let surface = state.overlays.top_surface().ok_or("surface")?;
        let index = plasma_tui_core::surface_rows(&state, surface)
            .items()
            .iter()
            .position(|row| row.id == "latest")
            .ok_or("latest")?;
        update(
            &mut state,
            Msg::OverlayMove {
                delta: index as isize,
            },
        );
        assert!(update(&mut state, Msg::OverlayAccept).is_empty());
        assert!(state.scroll.following(), "{overlay:?}");
        assert_eq!(state.composer.draft(), "unfinished draft");
        assert!(state.overlays.is_empty());
        let plan = renderer.plan(&state.blocks(), &[], false, 1.0, 80);
        assert!(plan.commit.is_empty());
        assert!(plan.tail.is_empty());
    }
    Ok(())
}

#[test]
fn wheel_target_routes_pointer_to_active_panel_and_prefers_popup() {
    use plasma_tui::runtime::{WheelTarget, wheel_target};
    use ratatui::layout::Rect;

    let area = Rect::new(0, 0, 80, 24);
    let view = layout::viewport_with_pending(area, 2, 2, false, 3, 0);
    let popup = Some(Rect::new(0, view.rule.y - 3, 80, 3));

    assert_eq!(
        wheel_target(view, popup, 5, view.tail.y),
        Some(WheelTarget::Transcript)
    );
    assert_eq!(
        wheel_target(view, popup, 5, view.rule.y - 1),
        Some(WheelTarget::Popup)
    );
    assert_eq!(
        wheel_target(view, None, 5, view.request.y),
        Some(WheelTarget::Request)
    );
    assert_eq!(
        wheel_target(view, None, 5, view.prompt.y),
        Some(WheelTarget::Prompt)
    );
    assert_eq!(
        wheel_target(view, None, 5, view.agents.y),
        Some(WheelTarget::Agents)
    );
    assert_eq!(wheel_target(view, None, 5, view.status.y), None);
}

#[test]
fn fullscreen_selection_copies_content_without_chrome_or_links() -> Test {
    use plasma_tui::link;
    use plasma_tui::select::{Prompt, Selection, selectable};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;
    use ratatui::text::{Line, Span};

    let theme = Theme::new(ColorTier::Mono, GlyphTier::Blocks);
    let area = Rect::new(0, 0, 60, 12);
    let screen = Screen {
        tail: vec![
            Line::from(vec![
                Span::raw("  "),
                Span::raw("│ "),
                Span::raw("first line"),
            ]),
            Line::from(vec![
                Span::raw("  "),
                Span::raw(link::mark("docs", "https://example.com")),
                Span::raw(" end"),
            ]),
        ],
        tail_from_top: true,
        prompt: vec![Line::from(vec![Span::raw("› "), Span::raw("hello world")])],
        status: Line::from("status row"),
        ..Screen::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
    let buffer = terminal.backend().buffer().clone();
    let map = selectable(&screen, Prompt::Text, area);

    assert!(Selection::start(&map, 0, area.height - 1).is_none());
    assert!(Selection::start(&map, 0, 0).is_none());

    let mut sel = Selection::start(&map, 4, 0).ok_or("transcript start")?;
    sel.drag(&map, 20, 1);
    assert_eq!(sel.text(&map, &buffer), "first line\ndocs end");

    let view = layout::viewport_with_pending(area, 1, 0, false, 0, 0);
    assert!(Selection::start(&map, 0, view.prompt.y).is_none());
    let mut draft = Selection::start(&map, 4, view.prompt.y).ok_or("prompt start")?;
    draft.drag(&map, 20, view.prompt.y);
    assert_eq!(draft.text(&map, &buffer), "hello world");
    Ok(())
}
