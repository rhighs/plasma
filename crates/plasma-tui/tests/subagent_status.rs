mod common;

use common as fixture;
use plasma_protocol::{TaskStatus, TaskUsage, TokenCache, TokenUsage};
use plasma_tui::agents;
use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{Effect, Msg, update};

#[test]
fn active_sub_count_excludes_main_and_terminal_tasks() {
    let mut state = fixture::ready();
    let mut shell = fixture::task(
        "shell",
        "ses_1",
        "shell_session",
        "shell",
        TaskStatus::Running,
        100.0,
        200.0,
    );
    shell.kind = Some("shell".into());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![
                shell,
                fixture::task(
                    "running",
                    "ses_1",
                    "ses_a",
                    "running",
                    TaskStatus::Running,
                    100.0,
                    200.0,
                ),
                fixture::task(
                    "waiting",
                    "ses_1",
                    "ses_b",
                    "waiting",
                    TaskStatus::Waiting,
                    100.0,
                    200.0,
                ),
                fixture::task(
                    "done",
                    "ses_1",
                    "ses_c",
                    "done",
                    TaskStatus::Completed,
                    100.0,
                    200.0,
                ),
                fixture::task(
                    "failed",
                    "ses_1",
                    "ses_d",
                    "failed",
                    TaskStatus::Failed,
                    100.0,
                    200.0,
                ),
            ],
        },
    );
    assert_eq!(agents::panel(&state).running_subs(), 2);
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 100.0))),
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_a".into(),
        },
    );
    assert_eq!(agents::panel(&state).running_subs(), 2);
    assert_eq!(agents::panel(&state).running_shells(), 1);
}

#[test]
fn background_shell_commands_anchor_to_session_panel_status_and_tasks_overlay() {
    let mut state = fixture::ready();
    let mut bg = fixture::task(
        "task_bg1",
        "ses_1",
        "",
        "cargo watch -x test",
        TaskStatus::Running,
        1_000.0,
        2_000.0,
    );
    bg.session_id = None;
    bg.kind = Some("shell".into());
    bg.log = Some("/tmp/plasma-task_bg1.log".into());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![bg],
        },
    );

    let panel = agents::panel(&state);
    assert_eq!(panel.running_subs(), 0);
    assert_eq!(panel.running_shells(), 1);
    assert_eq!(panel.agents.len(), 2, "main session + anchored bg shell");
    let shell_row = &panel.agents[1];
    assert_eq!(shell_row.kind, agents::RowKind::Shell);
    assert_eq!(shell_row.stoppable(), Some("task_bg1"));
    assert_eq!(shell_row.log.as_deref(), Some("/tmp/plasma-task_bg1.log"));

    // Verify rendering across all 4 color tiers (including NO_COLOR) and both glyph tiers.
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let lines = agents::panel_lines(&panel, Some(1), None, 6_000.0, 90, theme);
            let joined: Vec<String> = lines
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            assert!(
                joined
                    .iter()
                    .any(|r| r.contains("cargo watch -x test") && r.contains("bg")),
                "missing bg shell row in {joined:?}"
            );
            assert!(
                joined
                    .iter()
                    .any(|r| r.contains("enter output") && r.contains("x stop")),
                "missing focused shell hints in {joined:?}"
            );
            let status = layout::status_line(
                &StatusInput {
                    model: Some("openai/gpt-5.4"),
                    bg_shells: panel.running_shells(),
                    ..StatusInput::default()
                },
                90,
                theme,
            );
            let status_text: String = status.spans.iter().map(|s| s.content.as_ref()).collect();
            assert!(status_text.contains("1 bg"), "{status_text:?}");
        }
    }

    // `/tasks` overlay also lists anchored background commands cleanly.
    let rows = plasma_tui_core::overlay::agent_rows(&state);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "task:task_bg1");
    assert_eq!(rows[0].title, "$ cargo watch -x test");
}

#[test]
fn status_count_is_visible_in_all_theme_tiers_and_hidden_at_zero() {
    for count in [0, 1, 2, 3] {
        let input = StatusInput {
            model: Some("anthropic/claude-sonnet-with-an-extra-long-model-name"),
            directory: Some("/Users/developer/projects/a-long-project-directory"),
            branch: Some("long-feature-branch"),
            cost: Some(12.34),
            waiting: 2,
            subagents: count,
            ..StatusInput::default()
        };
        let segments = layout::fitted_segments(&input, u16::MAX, Theme::default());
        let sub = segments
            .iter()
            .find(|segment| segment.kind == SegmentKind::Subagents);
        if count == 0 {
            assert!(sub.is_none());
            continue;
        }
        let expected = format!(
            "{count} {}",
            if count == 1 { "subagent" } else { "subagents" }
        );
        assert_eq!(
            sub.map(|segment| segment.text()).as_deref(),
            Some(expected.as_str())
        );
        for color in [
            ColorTier::TrueColor,
            ColorTier::Ansi256,
            ColorTier::Ansi16,
            ColorTier::Mono,
        ] {
            for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                for width in [40, 60, 80, 120] {
                    let line = layout::status_line(&input, width, Theme::new(color, glyph));
                    let text: String = line
                        .spans
                        .iter()
                        .map(|span| span.content.as_ref())
                        .collect();
                    assert!(
                        text.contains(&expected),
                        "{width} {color:?} {glyph:?}: {text}"
                    );
                    assert!(line.width() <= usize::from(width));
                }
            }
        }
    }
}

#[test]
fn subagent_tokens_follow_live_steps_and_count_each_output_once() {
    let mut state = fixture::ready();
    let task = fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        "explore",
        TaskStatus::Running,
        1_000.0,
        1_000.0,
    );
    let mut resumed = fixture::task(
        "task_b",
        "ses_1",
        "ses_a",
        "explore",
        TaskStatus::Running,
        1_500.0,
        1_500.0,
    );
    resumed.kind = Some("resumed".into());
    let step = |input, read, output| TokenUsage {
        input,
        output,
        reasoning: 3.0,
        cache: TokenCache { read, write: 11.0 },
    };
    let read = |tasks: &[&plasma_protocol::TaskInfo], seq, output, last: Option<TokenUsage>| {
        let tasks = tasks
            .iter()
            .map(|task| {
                let mut task = (*task).clone();
                task.usage = Some(TaskUsage {
                    cost: 0.0,
                    tokens: step(10_000_000.0, 0.0, output),
                    last_step_tokens: last.clone(),
                    last_step_seq: Some(seq),
                });
                task
            })
            .collect();
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks,
        }
    };
    let shown = |state: &plasma_tui_core::AppState| {
        let panel = agents::panel(state);
        assert_eq!(panel.agents.len(), 2);
        (panel.agents[1].input, panel.agents[1].output)
    };
    let live = |seq, tokens: Option<TokenUsage>, aborted| {
        let mut event = fixture::event(
            &format!("step_{seq}"),
            if aborted {
                "session.step.failed"
            } else {
                "session.step.ended"
            },
            2_000.0,
            serde_json::json!({
                "sessionID": "ses_a", "assistantMessageID": format!("msg_{seq}"),
                "finish": "stop", "cost": 0.0, "tokens": tokens,
                "error": { "type": "aborted", "message": "Step interrupted" },
            }),
        );
        event.durable = Some(plasma_protocol::DurableEvent {
            aggregate_id: "ses_a".into(),
            seq,
            version: 1,
        });
        Msg::Event(Box::new(event))
    };
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task.clone()],
        },
    );
    assert_eq!(shown(&state), (None, None));

    let first = step(2_000.0, 10_000.0, 1_200.0);
    let second = step(1_000.0, 7_000.0, 241.0);
    update(&mut state, live(3, Some(first.clone()), false));
    assert_eq!(shown(&state), (Some(12_011), Some(1_200)));
    update(&mut state, live(5, Some(second.clone()), false));
    assert_eq!(shown(&state), (Some(8_011), Some(1_441)));

    update(&mut state, live(3, Some(first.clone()), false));
    update(&mut state, live(5, Some(second.clone()), false));
    assert_eq!(shown(&state), (Some(8_011), Some(1_441)));

    update(&mut state, read(&[&task], 5, 1_441.0, Some(second.clone())));
    assert_eq!(shown(&state), (Some(8_011), Some(1_441)));
    update(&mut state, live(7, Some(step(3.0, 0.0, 29.0)), false));
    update(&mut state, read(&[&task], 3, 1_200.0, Some(first)));
    update(&mut state, live(5, Some(second), false));
    assert_eq!(shown(&state), (Some(14), Some(1_470)));

    let effects = update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "reset",
            "stream.reset",
            2_100.0,
            serde_json::json!({}),
        ))),
    );
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::FetchTasks { session_id } if session_id == "ses_1")
    ));
    let ninth = step(4_000.0, 0.0, 530.0);
    update(
        &mut state,
        read(&[&task, &resumed], 9, 2_000.0, Some(ninth.clone())),
    );
    update(&mut state, live(9, Some(ninth), false));
    fixture::load_child(
        &mut state,
        "ses_a",
        vec![fixture::assistant("stale", 1.0, 2.0, vec![])],
    );
    assert_eq!(shown(&state), (Some(4_011), Some(2_000)));

    update(&mut state, live(10, None, false));
    assert_eq!(shown(&state), (None, Some(2_000)));
    let render = |state: &plasma_tui_core::AppState| {
        agents::panel_lines(
            &agents::panel(state),
            None,
            None,
            3_000.0,
            80,
            Theme::new(ColorTier::Mono, GlyphTier::Ascii),
        )[1]
        .to_string()
    };
    assert!(render(&state).contains("     - in"));
    update(&mut state, live(11, Some(TokenUsage::default()), true));
    assert_eq!(shown(&state), (Some(0), Some(2_000)));
    assert!(render(&state).contains("     0 in"));
}

fn usage_task() -> plasma_protocol::TaskInfo {
    fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        "explore",
        TaskStatus::Running,
        1_000.0,
        2_000.0,
    )
}

fn load_usage_task(state: &mut plasma_tui_core::AppState, task: plasma_protocol::TaskInfo) {
    update(
        state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
}

fn usage_step(state: &mut plasma_tui_core::AppState, seq: u64, tokens: Option<TokenUsage>) {
    let mut event = fixture::event(
        &format!("step_{seq}"),
        "session.step.ended",
        2_000.0,
        serde_json::json!({
            "sessionID": "ses_a", "assistantMessageID": format!("msg_{seq}"),
            "finish": "stop", "cost": 0.0, "tokens": tokens,
        }),
    );
    event.durable = Some(plasma_protocol::DurableEvent {
        aggregate_id: "ses_a".into(),
        seq,
        version: 1,
    });
    update(state, Msg::Event(Box::new(event)));
}

fn shown_usage(state: &plasma_tui_core::AppState) -> (Option<u64>, Option<u64>) {
    let panel = agents::panel(state);
    let row = &panel.agents[1];
    (row.input, row.output)
}

#[test]
fn a_long_subagent_shows_its_newest_prompt_and_all_its_output_under_that_label() {
    let mut state = fixture::ready();
    let mut task = fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        "explore",
        TaskStatus::Running,
        1_000.0,
        2_000.0,
    );
    task.usage = Some(TaskUsage {
        cost: 4.0,
        tokens: TokenUsage {
            input: 10_000_000.0,
            output: 40_000.0,
            reasoning: 0.0,
            cache: TokenCache {
                read: 0.0,
                write: 0.0,
            },
        },
        last_step_tokens: Some(TokenUsage {
            input: 20_000.0,
            output: 500.0,
            reasoning: 0.0,
            cache: TokenCache {
                read: 100_000.0,
                write: 0.0,
            },
        }),
        last_step_seq: Some(400),
    });
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let panel = agents::panel(&state);
    assert_eq!(panel.agents[1].input, Some(120_000));
    assert_eq!(panel.agents[1].output, Some(40_000));
    let text = agents::panel_lines(
        &panel,
        None,
        None,
        3_000.0,
        100,
        Theme::new(ColorTier::Mono, GlyphTier::Ascii),
    )
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    assert!(text.contains("120k in"), "{text}");
    assert!(text.contains("40k out"), "{text}");
    assert!(!text.contains("in: latest step"), "{text}");
}

#[test]
fn subagent_usage_distinguishes_missing_and_zero_across_live_steps_and_refresh() {
    let mut state = fixture::ready();
    let mut task = usage_task();
    load_usage_task(&mut state, task.clone());
    let check = |state: &plasma_tui_core::AppState, expected, text: &str| {
        assert_eq!(shown_usage(state), expected);
        let line = agents::panel_lines(
            &agents::panel(state),
            None,
            None,
            3_000.0,
            80,
            Theme::new(ColorTier::Mono, GlyphTier::Ascii),
        )[1]
        .to_string();
        assert!(line.contains(text), "{line}");
    };

    usage_step(&mut state, 2, None);
    check(&state, (None, None), "- in      - out");
    usage_step(&mut state, 4, Some(TokenUsage::default()));
    check(&state, (Some(0), Some(0)), "0 in      0 out");
    usage_step(&mut state, 6, None);
    check(&state, (None, Some(0)), "- in      0 out");

    task.usage = Some(TaskUsage {
        cost: 0.0,
        tokens: TokenUsage::default(),
        last_step_tokens: None,
        last_step_seq: Some(6),
    });
    load_usage_task(&mut state, task.clone());
    load_usage_task(&mut state, task);
    check(&state, (None, Some(0)), "- in      0 out");
}

#[test]
fn subagent_usage_recovers_zero_from_legacy_snapshots() -> Result<(), serde_json::Error> {
    let zero = TokenUsage::default();
    let mut input = zero.clone();
    input.input = 12.0;
    let mut reasoning = zero.clone();
    reasoning.reasoning = 12.0;
    let mut read = zero.clone();
    read.cache.read = 12.0;
    let mut write = zero.clone();
    write.cache.write = 12.0;

    for checkpoint in [None, Some(6)] {
        for (total, last, expected) in [
            (&input, None, (None, Some(0))),
            (&reasoning, None, (None, Some(0))),
            (&read, None, (None, Some(0))),
            (&write, None, (None, Some(0))),
            (&zero, None, (None, None)),
            (&zero, Some(&zero), (Some(0), Some(0))),
        ] {
            let mut wire = serde_json::json!({
                "cost": 0.0, "tokens": total, "lastStepTokens": last,
            });
            if let Some(seq) = checkpoint {
                wire["lastStepSeq"] = serde_json::json!(seq);
            }
            let mut task = usage_task();
            task.usage = Some(serde_json::from_value(wire)?);
            let mut state = fixture::ready();
            load_usage_task(&mut state, task);
            assert_eq!(shown_usage(&state), expected);

            usage_step(&mut state, 6, None);
            let expected_input = checkpoint.and(expected.0);
            assert_eq!(shown_usage(&state), (expected_input, expected.1));
        }
    }
    Ok(())
}

#[test]
fn subagent_usage_fills_only_missing_tokens_on_a_tied_snapshot() -> Result<(), serde_json::Error> {
    for list in [true, false] {
        let mut state = fixture::ready();
        let mut event_id = 0;
        let mut merge = |state: &mut plasma_tui_core::AppState,
                         seq,
                         total: &TokenUsage,
                         last: Option<TokenUsage>|
         -> Result<(), serde_json::Error> {
            let usage = serde_json::json!({
                "cost": 0.0, "tokens": total,
                "lastStepSeq": seq, "lastStepTokens": last,
            });
            if list {
                let mut task = usage_task();
                task.usage = Some(serde_json::from_value(usage)?);
                load_usage_task(state, task);
            } else {
                event_id += 1;
                let event = fixture::event(
                    &format!("usage_task_{event_id}"),
                    "task.updated",
                    2_000.0,
                    serde_json::json!({
                        "task": {
                            "id": "task_a", "parentID": "ses_1", "sessionID": "ses_a",
                            "title": "explore", "status": "running",
                            "dependencies": [], "background": true,
                            "time": {"created": 1_000.0, "updated": 2_000.0, "started": 1_000.0},
                            "usage": usage,
                        },
                    }),
                );
                update(state, Msg::Event(Box::new(event)));
            }
            Ok(())
        };

        let zero = TokenUsage::default();
        let total = TokenUsage {
            input: 12.0,
            ..zero.clone()
        };
        merge(&mut state, 6, &zero, None)?;
        assert_eq!(shown_usage(&state), (None, None));
        merge(&mut state, 8, &total, None)?;
        assert_eq!(shown_usage(&state), (None, Some(0)));

        // Neither a lower checkpoint with explicit zero nor a lower unknown
        // snapshot can supply or erase usage at the accepted checkpoint.
        merge(&mut state, 6, &zero, Some(zero.clone()))?;
        merge(&mut state, 6, &zero, None)?;
        assert_eq!(shown_usage(&state), (None, Some(0)));

        merge(&mut state, 8, &total, Some(zero.clone()))?;
        assert_eq!(shown_usage(&state), (Some(0), Some(0)));
        merge(&mut state, 8, &total, None)?;
        assert_eq!(shown_usage(&state), (Some(0), Some(0)));
        merge(&mut state, 8, &total, Some(total.clone()))?;
        assert_eq!(shown_usage(&state), (Some(0), Some(0)));
        merge(&mut state, 6, &zero, None)?;
        assert_eq!(shown_usage(&state), (Some(0), Some(0)));

        // An entirely ambiguous checkpoint can acquire zero evidence, too.
        merge(&mut state, 10, &zero, None)?;
        assert_eq!(shown_usage(&state), (None, Some(0)));
        merge(&mut state, 10, &zero, Some(zero.clone()))?;
        assert_eq!(shown_usage(&state), (Some(0), Some(0)));
        merge(&mut state, 10, &zero, None)?;
        assert_eq!(shown_usage(&state), (Some(0), Some(0)));
    }
    Ok(())
}

#[test]
fn subagent_usage_keeps_the_accepted_snapshot_at_an_equal_checkpoint() -> Result<(), &'static str> {
    let snapshot = |seq, output, last_input: Option<f64>| {
        let mut task = usage_task();
        task.usage = Some(TaskUsage {
            cost: 0.0,
            tokens: TokenUsage {
                input: 12.0,
                output,
                ..TokenUsage::default()
            },
            last_step_tokens: last_input.map(|input| TokenUsage {
                input,
                ..TokenUsage::default()
            }),
            last_step_seq: Some(seq),
        });
        task
    };
    let older = snapshot(8, 8.0, Some(1.0_f64));
    let newer = snapshot(8, 10.0, Some(2.0));
    for list in [true, false] {
        let merge = |state: &mut plasma_tui_core::AppState, task: &plasma_protocol::TaskInfo| {
            if list {
                load_usage_task(state, task.clone());
            } else {
                state.tasks.apply_task(task);
            }
        };
        let without_step = snapshot(8, 10.0, None);
        for pair in [[&older, &without_step], [&without_step, &older]] {
            let mut state = fixture::ready();
            for task in pair {
                merge(&mut state, task);
            }
            assert_eq!(shown_usage(&state), (Some(1), Some(10)));
        }

        for pair in [[&older, &newer], [&newer, &older]] {
            let mut state = fixture::ready();
            for task in pair {
                merge(&mut state, task);
            }
            assert_eq!(shown_usage(&state), (Some(2), Some(10)));

            // A tied read cannot replace the accepted latest-step tokens.
            merge(&mut state, &snapshot(8, 10.0, Some(9.0)));
            assert_eq!(shown_usage(&state), (Some(2), Some(10)));

            for (output, last_input) in [(11.0, Some(9.0)), (0.0, Some(0.0)), (0.0, None)] {
                let mut lower = snapshot(6, output, last_input);
                if output == 0.0 {
                    lower.usage.as_mut().ok_or("missing snapshot usage")?.tokens =
                        TokenUsage::default();
                }
                merge(&mut state, &lower);
                assert_eq!(shown_usage(&state), (Some(2), Some(10)));
            }
        }
    }
    Ok(())
}

#[test]
fn stale_task_list_advances_child_usage_without_reverting_task_state() {
    for checkpoint in [8, 9] {
        let mut state = fixture::ready();
        let mut task = usage_task();
        task.usage = Some(TaskUsage {
            cost: 0.0,
            tokens: TokenUsage {
                input: 12.0,
                output: 8.0,
                ..TokenUsage::default()
            },
            last_step_tokens: None,
            last_step_seq: Some(8),
        });
        load_usage_task(&mut state, task.clone());

        let event = fixture::event(
            "task_waiting",
            "task.updated",
            3_000.0,
            serde_json::json!({
                "task": {
                    "id": "task_a", "parentID": "ses_1", "sessionID": "ses_a",
                    "title": "explore", "status": "waiting",
                    "dependencies": [], "background": true,
                    "time": {"created": 1_000.0, "updated": 3_000.0, "started": 1_000.0},
                },
            }),
        );
        update(&mut state, Msg::Event(Box::new(event)));
        assert_eq!(agents::panel(&state).agents[1].status, TaskStatus::Waiting);
        assert_eq!(shown_usage(&state), (None, Some(8)));

        // The delayed list read running metadata, then read the newer journal.
        task.usage = Some(TaskUsage {
            cost: 0.0,
            tokens: TokenUsage {
                input: 15.0,
                output: 11.0,
                ..TokenUsage::default()
            },
            last_step_tokens: Some(TokenUsage {
                input: 3.0,
                ..TokenUsage::default()
            }),
            last_step_seq: Some(checkpoint),
        });
        load_usage_task(&mut state, task);
        let row = &agents::panel(&state).agents[1];
        assert_eq!(row.status, TaskStatus::Waiting);
        assert_eq!((row.input, row.output), (Some(3), Some(11)));
    }
}

#[test]
fn task_list_cannot_apply_usage_from_a_replaced_child() {
    for updated in [2_000.0, 3_000.0] {
        let mut state = fixture::ready();
        let mut old = usage_task();
        let mut replacement = old.clone();
        replacement.session_id = Some("ses_replacement".into());
        replacement.time.updated = 3_000.0;
        state.tasks.apply_task(&replacement);

        old.time.updated = updated;
        old.usage = Some(TaskUsage {
            cost: 1.0,
            tokens: TokenUsage {
                output: 99.0,
                ..TokenUsage::default()
            },
            last_step_tokens: None,
            last_step_seq: Some(99),
        });
        // The event's child wins over both a stale list and a metadata tie.
        load_usage_task(&mut state, old);
        let row = &agents::panel(&state).agents[1];
        assert_eq!(row.session_id.as_deref(), Some("ses_replacement"));
        assert_eq!((row.input, row.output), (None, None));
        assert!(state.tasks.step_usage("ses_a").is_none());
    }
}

#[test]
fn legacy_refresh_preserves_cache_and_reasoning_only_usage_in_both_orders() {
    let mut cache_read = TokenUsage::default();
    cache_read.cache.read = 12.0;
    let mut cache_write = TokenUsage::default();
    cache_write.cache.write = 12.0;
    let reasoning = TokenUsage {
        reasoning: 12.0,
        ..TokenUsage::default()
    };
    for tokens in [cache_read, cache_write, reasoning] {
        let mut unknown = usage_task();
        unknown.usage = Some(TaskUsage {
            cost: 0.0,
            tokens: TokenUsage::default(),
            last_step_tokens: None,
            last_step_seq: None,
        });
        let mut reported = unknown.clone();
        reported.usage = Some(TaskUsage {
            cost: 0.0,
            tokens,
            last_step_tokens: None,
            last_step_seq: None,
        });
        for (first, second, first_output) in
            [(&unknown, &reported, None), (&reported, &unknown, Some(0))]
        {
            let mut state = fixture::ready();
            load_usage_task(&mut state, first.clone());
            assert_eq!(shown_usage(&state), (None, first_output));
            load_usage_task(&mut state, second.clone());
            assert_eq!(shown_usage(&state), (None, Some(0)));
        }
    }
}

#[test]
fn stale_legacy_refresh_keeps_known_input_when_totals_tie() {
    let mut reported = usage_task();
    let tokens = TokenUsage {
        input: 12.0,
        output: 8.0,
        ..TokenUsage::default()
    };
    reported.usage = Some(TaskUsage {
        cost: 0.0,
        tokens: tokens.clone(),
        last_step_tokens: Some(TokenUsage {
            input: 3.0,
            ..TokenUsage::default()
        }),
        last_step_seq: None,
    });
    let mut unknown = reported.clone();
    unknown.time.updated -= 1.0;
    unknown.usage = Some(TaskUsage {
        cost: 0.0,
        tokens,
        last_step_tokens: None,
        last_step_seq: None,
    });
    for (first, second) in [(&unknown, &reported), (&reported, &unknown)] {
        let mut state = fixture::ready();
        load_usage_task(&mut state, first.clone());
        load_usage_task(&mut state, second.clone());
        assert_eq!(shown_usage(&state), (Some(3), Some(8)));
    }
}

#[test]
fn legacy_output_survives_partial_reads_without_double_counting() {
    let snapshot = |checkpoint, output| {
        let mut task = usage_task();
        task.usage = Some(TaskUsage {
            cost: 0.0,
            tokens: TokenUsage {
                output,
                ..TokenUsage::default()
            },
            last_step_tokens: None,
            last_step_seq: checkpoint,
        });
        task
    };
    let mut state = fixture::ready();
    load_usage_task(&mut state, snapshot(None, 100.0));
    load_usage_task(&mut state, snapshot(Some(4), 60.0));
    assert_eq!(shown_usage(&state).1, Some(100));
    for (seq, output) in [(5, 0.0), (6, 20.0)] {
        usage_step(
            &mut state,
            seq,
            Some(TokenUsage {
                output,
                ..TokenUsage::default()
            }),
        );
        assert_eq!(shown_usage(&state).1, Some(100));
    }
    load_usage_task(&mut state, snapshot(Some(6), 120.0));
    assert_eq!(shown_usage(&state).1, Some(120));
}

#[test]
fn subagent_time_stays_at_the_right_edge_beside_token_counts() {
    let mut state = fixture::ready();
    let mut task = fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        &"探索 long subagent title ".repeat(10),
        TaskStatus::Running,
        1_000.0,
        1_000.0,
    );
    task.usage = Some(TaskUsage {
        cost: 0.0,
        tokens: TokenUsage {
            input: 12_000.0,
            output: 1_200.0,
            ..TokenUsage::default()
        },
        last_step_tokens: Some(TokenUsage {
            input: 12_000.0,
            output: 1_200.0,
            ..TokenUsage::default()
        }),
        last_step_seq: Some(2),
    });
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let rows = agents::panel(&state);
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            for width in [20, 40, 80, 120] {
                for (now, elapsed) in [(3_000.0, "2.0s"), (4_000.0, "3.0s")] {
                    let lines = agents::panel_lines(
                        &rows,
                        None,
                        None,
                        now,
                        width,
                        Theme::new(color, glyph),
                    );
                    let line = &lines[1];
                    let text = line.to_string();
                    assert!(text.ends_with(elapsed), "{text}");
                    assert_eq!(line.width(), usize::from(width - 2));
                    if width >= 40 {
                        assert!(
                            text.contains("12k in") && text.contains("1.2k out"),
                            "{text}"
                        );
                        let mut changed = rows.clone();
                        changed.agents[1].title = "short".into();
                        changed.agents[1].input = Some(9);
                        changed.agents[1].output = Some(100_000);
                        let changed = agents::panel_lines(
                            &changed,
                            Some(1),
                            None,
                            now,
                            width,
                            Theme::new(color, glyph),
                        );
                        let changed = changed[1].to_string();
                        let column = |text: &str, word: &str| {
                            text.split_once(word)
                                .map(|(prefix, _)| layout::measure(prefix))
                        };
                        for word in [" in ", " out ", elapsed] {
                            let original = column(&text, word);
                            assert!(original.is_some(), "missing {word:?} in {text:?}");
                            assert_eq!(original, column(&changed, word));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn resumed_sessions_show_queued_and_blocked_without_counting_as_running() {
    let mut state = fixture::ready();
    let make = |id, title, status| {
        let mut task = fixture::task(id, "ses_1", id, title, status, 100.0, 100.0);
        task.kind = Some("resumed".into());
        task
    };
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![
                make("a", "Replay", TaskStatus::Pending),
                make("b", "Telemetry", TaskStatus::Blocked),
                make("c", "Suggestions", TaskStatus::Running),
                make("d", "Finished", TaskStatus::Completed),
            ],
        },
    );
    let panel = agents::panel(&state);
    assert_eq!(panel.agents.len(), 4);
    assert_eq!(panel.running_subs(), 1);
    for tier in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(tier, glyph);
            let lines = agents::panel_lines(&panel, None, None, 200.0, 100, theme);
            let text: Vec<String> = lines
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            assert!(
                text.iter()
                    .any(|line| line.contains("resumed") && line.contains("queued"))
            );
            assert!(
                text.iter()
                    .any(|line| line.contains("resumed") && line.contains("blocked"))
            );
            assert!(lines.iter().flat_map(|line| &line.spans).any(|s| s.content
                == format!("{} ", agents::spinner(200.0, theme))
                && s.style == theme.style(plasma_tui::theme::TextRole::ResumedRunning)));
        }
    }
}

#[test]
fn rows_read_their_task_state_and_stop_only_reaches_unfinished_subagents() {
    let mut state = fixture::ready();
    let make = |id, status, kind: Option<&str>| {
        let mut task = fixture::task(id, "ses_1", id, id, status, 100.0, 100.0);
        task.kind = kind.map(Into::into);
        task
    };
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![
                make("ran", TaskStatus::Running, None),
                make("held", TaskStatus::Pending, None),
                make("asks", TaskStatus::Waiting, None),
                make("done", TaskStatus::Completed, None),
                make("attached", TaskStatus::Running, Some("resumed")),
            ],
        },
    );
    let panel = agents::panel(&state);
    let stoppable: Vec<&str> = panel
        .agents
        .iter()
        .filter_map(agents::AgentRow::stoppable)
        .collect();
    assert_eq!(stoppable, ["asks", "held", "ran"]);
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let text: Vec<String> = agents::panel_lines(&panel, None, None, 200.0, 100, theme)
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    let row = |name: &str| text.iter().find(|line| line.contains(name));
    assert!(row("held").is_some_and(|line| line.contains("queued")));
    assert!(row("asks").is_some_and(|line| line.contains("needs you")));
    assert!(row("asks").is_some_and(|line| !line.contains("enter")));
    let at = panel
        .agents
        .iter()
        .position(|r| r.stoppable() == Some("asks"));
    let focused: Vec<String> = agents::panel_lines(&panel, at, None, 200.0, 100, theme)
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(
        focused
            .iter()
            .any(|line| line.contains("asks") && line.contains("needs you  enter"))
    );
    assert!(row("ran").is_some_and(|line| !line.contains("queued")));
    assert!(row("done").is_none());
}

#[test]
fn the_default_agent_window_keeps_a_blocked_resume_visible() {
    let mut state = fixture::ready();
    let mut tasks: Vec<_> = (0..8)
        .map(|n| {
            let id = format!("ses_{n}_child");
            fixture::task(&id, "ses_1", &id, &id, TaskStatus::Running, 100.0, 100.0)
        })
        .collect();
    let mut blocked = fixture::task(
        "resume",
        "ses_1",
        "ses_resume",
        "attached work",
        TaskStatus::Blocked,
        200.0,
        200.0,
    );
    blocked.kind = Some("resumed".into());
    tasks.push(blocked);
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks,
        },
    );
    let panel = agents::panel(&state);
    let window = agents::window(&panel, None, None);
    assert!(
        panel.agents[window]
            .iter()
            .any(|row| row.resumed && row.status == TaskStatus::Blocked)
    );
    assert_eq!(panel.running_subs(), 8);
}

#[test]
fn a_resumed_child_has_one_row_under_its_attachment() {
    let mut state = fixture::ready();
    let task =
        |id, parent, child| fixture::task(id, parent, child, id, TaskStatus::Running, 100.0, 100.0);
    let mut resume = task("resume", "ses_1", "attached");
    resume.kind = Some("resumed".into());
    for (parent, tasks) in [
        ("ses_1", vec![task("native", "ses_1", "native"), resume]),
        (
            "native",
            vec![
                task("original", "native", "attached"),
                task("sibling", "native", "sibling"),
            ],
        ),
        ("attached", vec![task("child", "attached", "nested")]),
    ] {
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: parent.into(),
                tasks,
            },
        );
    }
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session(
            "attached",
            Some("native"),
            100.0,
        ))),
    );
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "attached".into(),
        },
    );
    let panel = agents::panel(&state);
    let rows: Vec<_> = panel
        .agents
        .iter()
        .map(|row| (row.session_id.as_deref(), row.branch.as_str()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (Some("ses_1"), ""),
            (Some("native"), ""),
            (Some("sibling"), "└─ "),
            (Some("attached"), ""),
            (Some("nested"), "└─ ")
        ]
    );
    assert!(panel.agents[3].resumed && panel.agents[3].current);
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::Mono, glyphs);
        let lines = agents::panel_lines(&panel, None, None, 200.0, 100, theme);
        let arrow = format!("{} ", theme.arrow());
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.spans.first().is_some_and(|span| span.content == arrow))
                .count(),
            1
        );
    }
}

#[test]
fn matching_slugs_show_session_ids_in_the_panel_and_transcript() {
    let mut state = fixture::ready();
    let tasks = ["ses_one", "ses_two"].map(|id| {
        let mut task = fixture::task(
            id,
            "ses_1",
            id,
            "Review a patch",
            TaskStatus::Running,
            100.0,
            100.0,
        );
        task.slug = Some("reviewer".into());
        task
    });
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: tasks.into(),
        },
    );
    let panel = agents::panel(&state);
    let blocks = plasma_tui::transcript::subagents(&state.tasks, state.active_session());
    for (index, name) in ["reviewer (one)", "reviewer (two)"].into_iter().enumerate() {
        assert_eq!(panel.agents[index + 1].name, name);
        assert_eq!(blocks[index].name, name);
        assert_eq!(blocks[index].task.slug.as_deref(), Some("reviewer"));
    }
}

#[test]
fn an_idle_child_row_shows_its_task_outcome() {
    use plasma_tui_core::RowState;
    use plasma_tui_core::overlay::agent_rows;
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![
                fixture::task(
                    "done",
                    "ses_1",
                    "ses_c",
                    "done",
                    TaskStatus::Completed,
                    100.0,
                    200.0,
                ),
                fixture::task(
                    "failed",
                    "ses_1",
                    "ses_d",
                    "failed",
                    TaskStatus::Failed,
                    100.0,
                    200.0,
                ),
            ],
        },
    );
    for id in ["ses_c", "ses_d"] {
        update(
            &mut state,
            Msg::SessionLoaded(Box::new(fixture::session(id, Some("ses_1"), 100.0))),
        );
    }
    let mut states: Vec<(String, RowState)> = agent_rows(&state)
        .into_iter()
        .map(|row| (row.id, row.state))
        .collect();
    states.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        states,
        [
            ("ses_c".to_string(), RowState::Completed),
            ("ses_d".to_string(), RowState::Failed)
        ]
    );
}

#[test]
fn an_idle_main_session_shows_no_activity() {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1.0,
            2.0,
            vec![fixture::text("done")],
        )],
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![fixture::task(
                "child",
                "ses_1",
                "ses_c",
                "child",
                TaskStatus::Running,
                100.0,
                200.0,
            )],
        },
    );
    let panel = agents::panel(&state);
    let main = panel
        .agents
        .iter()
        .find(|row| row.session_id.as_deref() == Some("ses_1"));
    assert_eq!(main.map(|row| row.activity.clone()), Some(None));
}

#[test]
fn running_subagent_panel_shows_active_retrying_and_stalled_across_all_tiers() {
    use plasma_tui::theme::TextRole;

    let mut state = fixture::ready();
    let now = 262_000.0;
    update(&mut state, Msg::Tick { now });

    let mut active_task = fixture::task(
        "tsk_active",
        "ses_1",
        "ses_active",
        "active worker",
        TaskStatus::Running,
        10_000.0,
        10_000.0,
    );
    active_task.slug = Some("active".into());

    let mut retry_task = fixture::task(
        "tsk_retry",
        "ses_1",
        "ses_retry",
        "retrying worker",
        TaskStatus::Running,
        10_000.0,
        10_000.0,
    );
    retry_task.slug = Some("retrier".into());

    let mut retry_unbounded = fixture::task(
        "tsk_retry_open",
        "ses_1",
        "ses_retry_open",
        "open retry",
        TaskStatus::Running,
        10_000.0,
        10_000.0,
    );
    retry_unbounded.slug = Some("openretry".into());

    let mut stalled_task = fixture::task(
        "tsk_stalled",
        "ses_1",
        "ses_stalled",
        "hung worker",
        TaskStatus::Running,
        10_000.0,
        10_000.0,
    );
    stalled_task.slug = Some("hung".into());

    let mut bg_shell = fixture::task(
        "tsk_shell",
        "ses_1",
        "",
        "cargo test --workspace",
        TaskStatus::Running,
        10_000.0,
        10_000.0,
    );
    bg_shell.session_id = None;
    bg_shell.kind = Some("shell".into());

    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![
                active_task,
                retry_task,
                retry_unbounded,
                stalled_task,
                bg_shell,
            ],
        },
    );

    // Recent activity on active_sub (5s ago).
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_act_active",
            "session.activity",
            now - 5_000.0,
            serde_json::json!({ "sessionID": "ses_active", "text": "reading tests" }),
        ))),
    );
    // Stale activity on retry_sub & stalled_sub, overridden by retry / stalled labels.
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_act_retry",
            "session.activity",
            10_000.0,
            serde_json::json!({ "sessionID": "ses_retry", "text": "stale retry text" }),
        ))),
    );
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_act_stalled",
            "session.activity",
            10_000.0,
            serde_json::json!({ "sessionID": "ses_stalled", "text": "stale hung text" }),
        ))),
    );
    // Retry statuses on ses_retry (2/8) and ses_retry_open (#3).
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_retry_status",
            "session.status",
            now - 2_000.0,
            serde_json::json!({
                "sessionID": "ses_retry",
                "status": { "type": "retry", "attempt": 2, "of": 8, "wait": 5_000.0 }
            }),
        ))),
    );
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_retry_open_status",
            "session.status",
            now - 2_000.0,
            serde_json::json!({
                "sessionID": "ses_retry_open",
                "status": { "type": "retry", "attempt": 3 }
            }),
        ))),
    );

    let panel = agents::panel(&state);
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let lines = agents::panel_lines(&panel, None, None, now, 120, theme);
            let find = |needle: &str| {
                lines
                    .iter()
                    .find(|line| line.to_string().contains(needle))
                    .cloned()
            };

            // 1. Active subagent keeps running spinner + activity text.
            let active_line = find("active worker");
            let Some(active_line) = active_line else {
                panic!("missing active row for {color:?}/{glyph:?}");
            };
            let active_text = active_line.to_string();
            assert!(active_text.contains("reading tests"), "{active_text:?}");
            assert!(!active_text.contains("stalled"), "{active_text:?}");
            assert!(!active_text.contains("retrying"), "{active_text:?}");
            assert!(
                active_line
                    .spans
                    .iter()
                    .any(|s| s.content == format!("{} ", theme.spinner(now))
                        && s.style == theme.style(TextRole::Running)),
                "active spinner role mismatch ({color:?}/{glyph:?}): {:?}",
                active_line.spans
            );

            // 2. Retrying subagent (2/8) shows Waiting role, hides stale activity, does not shimmer.
            let retry_line = find("retrying worker");
            let Some(retry_line) = retry_line else {
                panic!("missing retry row for {color:?}/{glyph:?}");
            };
            let retry_text = retry_line.to_string();
            assert!(retry_text.contains("retrying 2/8"), "{retry_text:?}");
            assert!(!retry_text.contains("stale retry text"), "{retry_text:?}");
            assert!(
                retry_line
                    .spans
                    .iter()
                    .any(|s| s.content.contains("retrying 2/8")
                        && s.style == theme.style(TextRole::Waiting)),
                "retry label must use Waiting role ({color:?}/{glyph:?}): {:?}",
                retry_line.spans
            );
            assert!(
                retry_line.spans.iter().any(|s| s.content == "retrier"
                    && s.style
                        == theme
                            .style(TextRole::Primary)
                            .add_modifier(ratatui::style::Modifier::BOLD)),
                "retrying name must not shimmer ({color:?}/{glyph:?}): {:?}",
                retry_line.spans
            );

            // 2b. Retrying subagent without `of` shows `retrying #3`.
            let retry_open_line = find("open retry");
            let Some(retry_open_line) = retry_open_line else {
                panic!("missing open retry row for {color:?}/{glyph:?}");
            };
            assert!(
                retry_open_line.to_string().contains("retrying #3"),
                "{}",
                retry_open_line
            );

            // 3. Stalled subagent (252s = 4m12s) shows Warning role + static bullet, hides stale activity.
            let stalled_line = find("hung worker");
            let Some(stalled_line) = stalled_line else {
                panic!("missing stalled row for {color:?}/{glyph:?}");
            };
            let stalled_text = stalled_line.to_string();
            assert!(stalled_text.contains("stalled 4m12s"), "{stalled_text:?}");
            assert!(
                !stalled_text.contains("stale hung text"),
                "{stalled_text:?}"
            );
            assert!(
                stalled_line
                    .spans
                    .iter()
                    .any(|s| s.content == format!("{} ", theme.bullet())
                        && s.style == theme.style(TextRole::Warning)),
                "stalled mark must be Warning bullet ({color:?}/{glyph:?}): {:?}",
                stalled_line.spans
            );
            assert!(
                stalled_line
                    .spans
                    .iter()
                    .any(|s| s.content.contains("stalled 4m12s")
                        && s.style == theme.style(TextRole::Warning)),
                "stalled label must use Warning role ({color:?}/{glyph:?}): {:?}",
                stalled_line.spans
            );

            // 4. Long-running background shell is never flagged as stalled.
            let shell_line = find("cargo test --workspace");
            let Some(shell_line) = shell_line else {
                panic!("missing shell row for {color:?}/{glyph:?}");
            };
            assert!(
                !shell_line.to_string().contains("stalled"),
                "shell row must not be marked stalled: {}",
                shell_line
            );
        }
    }

    // Progress on the stalled subagent immediately clears the stalled warning.
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_stalled_recovers",
            "session.text.delta",
            now - 1_000.0,
            serde_json::json!({
                "sessionID": "ses_stalled",
                "assistantMessageID": "msg_1",
                "ordinal": 0,
                "delta": "back"
            }),
        ))),
    );
    let recovered = agents::panel(&state);
    let lines = agents::panel_lines(
        &recovered,
        None,
        None,
        now,
        120,
        Theme::new(ColorTier::Mono, GlyphTier::Ascii),
    );
    let recovered_line = lines
        .iter()
        .find(|line| line.to_string().contains("hung worker"))
        .map(ToString::to_string)
        .unwrap_or_default();
    assert!(
        !recovered_line.contains("stalled"),
        "progress should clear stalled state: {recovered_line:?}"
    );
}

#[test]
fn subagent_panel_shows_short_model_names_and_updates_live() {
    use plasma_protocol::ModelRef;
    use plasma_tui::theme::TextRole;

    // 1. short_model strips leading `<provider>/`, trims whitespace, preserves `#effort`,
    //    and yields empty string for blank inputs.
    assert_eq!(
        agents::short_model("anthropic/claude-sonnet-4-5#high"),
        "claude-sonnet-4-5#high"
    );
    assert_eq!(agents::short_model("  openai/gpt-5.4  "), "gpt-5.4");
    assert_eq!(
        agents::short_model("claude-opus-4-6#max"),
        "claude-opus-4-6#max"
    );
    assert_eq!(
        agents::short_model("openrouter/anthropic/claude-sonnet-4-5"),
        "anthropic/claude-sonnet-4-5"
    );
    assert_eq!(agents::short_model(""), "");
    assert_eq!(agents::short_model("   "), "");
    assert_eq!(agents::short_model("anthropic/"), "");

    let now = 20_000.0;
    let mut state = fixture::ready();

    // Load main session with explicit model + effort variant.
    let mut main_session = fixture::session("ses_1", None, 10_000.0);
    main_session.title = Some("main task".into());
    main_session.model = Some(ModelRef {
        provider_id: "anthropic".into(),
        id: "claude-opus-4-6".into(),
        variant: Some("high".into()),
    });
    update(&mut state, Msg::SessionLoaded(Box::new(main_session)));

    // Subagent 1 carries its model directly on `task.model`.
    let mut sub_direct = fixture::task(
        "task_coder",
        "ses_1",
        "ses_coder",
        "implement parser",
        TaskStatus::Running,
        11_000.0,
        11_000.0,
    );
    sub_direct.slug = Some("coder".into());
    sub_direct.model = Some("openai/gpt-5.4#medium".into());

    // Subagent 2 has `task.model == None` and falls back to its child session's model.
    let mut sub_fallback = fixture::task(
        "task_review",
        "ses_1",
        "ses_review",
        "review patch",
        TaskStatus::Running,
        12_000.0,
        12_000.0,
    );
    sub_fallback.slug = Some("reviewer".into());
    sub_fallback.model = None;
    let mut review_session = fixture::session("ses_review", Some("ses_1"), 12_000.0);
    review_session.model = Some(ModelRef {
        provider_id: "google".into(),
        id: "gemini-2.5-pro".into(),
        variant: Some("low".into()),
    });
    update(&mut state, Msg::SessionLoaded(Box::new(review_session)));

    // Background shell row must never display a model badge even if `task.model` is populated.
    let mut bg_shell = fixture::task(
        "task_bg",
        "ses_1",
        "",
        "cargo watch -x test",
        TaskStatus::Running,
        13_000.0,
        13_000.0,
    );
    bg_shell.session_id = None;
    bg_shell.kind = Some("shell".into());
    bg_shell.model = Some("anthropic/should-not-show".into());

    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![sub_direct, sub_fallback, bg_shell],
        },
    );

    let panel = agents::panel(&state);
    assert_eq!(panel.agents.len(), 4);
    assert_eq!(
        panel.agents[0].model.as_deref(),
        Some("anthropic/claude-opus-4-6#high")
    );
    assert_eq!(
        panel.agents[1].model.as_deref(),
        Some("openai/gpt-5.4#medium")
    );
    assert_eq!(
        panel.agents[2].model.as_deref(),
        Some("google/gemini-2.5-pro#low")
    );
    assert_eq!(panel.agents[3].kind, agents::RowKind::Shell);
    assert_eq!(panel.agents[3].model, None);

    // 2. Normal width (100 cols) across all 4 ColorTiers and both GlyphTiers.
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let lines = agents::panel_lines(&panel, None, None, now, 100, theme);
            for line in &lines {
                assert!(
                    layout::measure(&line.to_string()) <= 100,
                    "overflow at 100 cols ({color:?}/{glyph:?}): {:?}",
                    line.to_string()
                );
            }

            let main_line = &lines[0];
            let main_text = main_line.to_string();
            assert!(
                main_text.contains("claude-opus-4-6#high"),
                "main row missing short model ({color:?}/{glyph:?}): {main_text:?}"
            );
            assert!(
                !main_text.contains("anthropic/"),
                "main row leaked provider prefix ({color:?}/{glyph:?}): {main_text:?}"
            );
            assert!(
                main_line
                    .spans
                    .iter()
                    .any(|s| s.content == "claude-opus-4-6#high"
                        && s.style == theme.style(TextRole::Faint)),
                "main model span should use Faint role ({color:?}/{glyph:?}): {:?}",
                main_line.spans
            );

            let coder_line = &lines[1];
            let coder_text = coder_line.to_string();
            assert!(
                coder_text.contains("gpt-5.4#medium"),
                "coder row missing short model ({color:?}/{glyph:?}): {coder_text:?}"
            );
            assert!(
                !coder_text.contains("openai/"),
                "coder row leaked provider prefix ({color:?}/{glyph:?}): {coder_text:?}"
            );
            assert!(
                coder_line
                    .spans
                    .iter()
                    .any(|s| s.content == "gpt-5.4#medium"
                        && s.style == theme.style(TextRole::Faint)),
                "coder model span should use Faint role ({color:?}/{glyph:?}): {:?}",
                coder_line.spans
            );

            let review_line = &lines[2];
            let review_text = review_line.to_string();
            assert!(
                review_text.contains("gemini-2.5-pro#low"),
                "reviewer row missing fallback model ({color:?}/{glyph:?}): {review_text:?}"
            );
            assert!(
                !review_text.contains("google/"),
                "reviewer row leaked provider prefix ({color:?}/{glyph:?}): {review_text:?}"
            );

            let shell_text = lines[3].to_string();
            assert!(
                shell_text.contains("cargo watch -x test"),
                "shell row missing command ({color:?}/{glyph:?}): {shell_text:?}"
            );
            assert!(
                !shell_text.contains("should-not-show"),
                "shell row must never render a model badge ({color:?}/{glyph:?}): {shell_text:?}"
            );
        }
    }

    // 3. Live model switch via `task.updated` immediately updates the panel and rendered row.
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_model_switch",
            "task.updated",
            15_000.0,
            serde_json::json!({
                "task": {
                    "id": "task_coder",
                    "title": "implement parser",
                    "parentID": "ses_1",
                    "sessionID": "ses_coder",
                    "status": "running",
                    "agent": "explore",
                    "slug": "coder",
                    "model": "anthropic/claude-sonnet-4-5#high",
                    "background": true,
                    "time": { "created": 11_000.0, "updated": 15_000.0, "started": 11_000.0 }
                }
            }),
        ))),
    );
    let updated_panel = agents::panel(&state);
    assert_eq!(
        updated_panel.agents[1].model.as_deref(),
        Some("anthropic/claude-sonnet-4-5#high")
    );
    let updated_lines = agents::panel_lines(
        &updated_panel,
        None,
        None,
        now,
        100,
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks),
    );
    let updated_coder = updated_lines[1].to_string();
    assert!(
        updated_coder.contains("claude-sonnet-4-5#high"),
        "updated coder row missing new model: {updated_coder:?}"
    );
    assert!(
        !updated_coder.contains("gpt-5.4#medium"),
        "updated coder row still showed old model: {updated_coder:?}"
    );

    // 4. Narrow widths (< 56 cols) omit the model badge cleanly without truncating names or clipping.
    for width in [39u16, 48u16, 55u16] {
        for color in [
            ColorTier::TrueColor,
            ColorTier::Ansi256,
            ColorTier::Ansi16,
            ColorTier::Mono,
        ] {
            for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                let theme = Theme::new(color, glyph);
                let lines = agents::panel_lines(&updated_panel, None, None, now, width, theme);
                for line in &lines {
                    let rendered = line.to_string();
                    assert!(
                        layout::measure(&rendered) <= usize::from(width),
                        "overflow at width {width} ({color:?}/{glyph:?}): {rendered:?}"
                    );
                }
                let main_text = lines[0].to_string();
                let coder_text = lines[1].to_string();
                let review_text = lines[2].to_string();
                assert!(
                    main_text.contains("main") && !main_text.contains("claude-opus"),
                    "w={width} main row should keep name and omit model: {main_text:?}"
                );
                assert!(
                    coder_text.contains("coder") && !coder_text.contains("claude-sonnet"),
                    "w={width} coder row should keep name and omit model: {coder_text:?}"
                );
                assert!(
                    review_text.contains("reviewer") && !review_text.contains("gemini"),
                    "w={width} reviewer row should keep name and omit model: {review_text:?}"
                );
            }
        }
    }

    // At width 56 the model badge reappears and rows still fit within bounds.
    let at_56 = agents::panel_lines(
        &updated_panel,
        None,
        None,
        now,
        56,
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks),
    );
    for line in &at_56 {
        assert!(
            layout::measure(&line.to_string()) <= 56,
            "overflow at width 56: {:?}",
            line.to_string()
        );
    }
    assert!(
        at_56[0].to_string().contains("claude-opus-4-6#high")
            || at_56[0].to_string().contains("claude-opus"),
        "width 56 should render model badge: {:?}",
        at_56[0].to_string()
    );

    // 5. Even a manually constructed Shell row with `model: Some(...)` never renders a model badge,
    //    and control characters / newlines / tabs in model strings are sanitised onto one line.
    let manual = agents::AgentPanel {
        agents: vec![
            agents::AgentRow {
                kind: agents::RowKind::Shell,
                name: "$".into(),
                resumed: false,
                title: "tail -f app.log".into(),
                model: Some("anthropic/secret-shell-model".into()),
                status: TaskStatus::Running,
                started: Some(10_000.0),
                completed: None,
                input: None,
                output: None,
                activity: None,
                retry: None,
                last_progress: None,
                session_id: None,
                task_id: Some("tsk_shell".into()),
                log: None,
                branch: String::new(),
                current: false,
            },
            agents::AgentRow {
                kind: agents::RowKind::Agent,
                name: "worker".into(),
                resumed: false,
                title: String::new(),
                model: Some("\x1b[31manthropic/claude\nsonnet\t4-5#high\x1b[0m".into()),
                status: TaskStatus::Running,
                started: Some(10_000.0),
                completed: None,
                input: Some(100),
                output: Some(50),
                activity: None,
                retry: None,
                last_progress: None,
                session_id: Some("ses_w".into()),
                task_id: Some("tsk_w".into()),
                log: None,
                branch: String::new(),
                current: false,
            },
        ],
    };
    let manual_lines = agents::panel_lines(
        &manual,
        None,
        None,
        now,
        100,
        Theme::new(ColorTier::Mono, GlyphTier::Ascii),
    );
    assert!(
        !manual_lines[0].to_string().contains("secret-shell-model"),
        "shell row rendered model badge: {:?}",
        manual_lines[0].to_string()
    );
    let sanitised_text = manual_lines[1].to_string();
    assert!(
        sanitised_text.contains("claude sonnet 4-5#high"),
        "model string not sanitised onto one line: {sanitised_text:?}"
    );
    assert!(
        !sanitised_text.contains('\x1b')
            && !sanitised_text.contains('\n')
            && !sanitised_text.contains('\t'),
        "sanitised model leaked control chars: {sanitised_text:?}"
    );
}

#[test]
fn tasks_overhaul_covers_todos_errors_overlay_actions_and_child_origin()
-> Result<(), Box<dyn std::error::Error>> {
    use plasma_protocol::{TodoItem, TodoStatus};
    use plasma_tui_core::overlay::{Overlay, RowState, agent_rows};
    use plasma_tui_core::{Effect, SessionStatus};

    // 1. Persisted SessionInfo.todos hydrates AppState::active_todos() on load.
    let mut state = fixture::ready();
    let mut root_info = fixture::session("ses_1", None, 100.0);
    root_info.todos = vec![TodoItem {
        id: "1".into(),
        title: "Ship tasks overhaul".into(),
        status: TodoStatus::InProgress,
        owner: Some("lead".into()),
    }];
    update(&mut state, Msg::SessionLoaded(Box::new(root_info)));
    assert_eq!(state.active_todos().len(), 1);
    assert_eq!(state.active_todos()[0].title, "Ship tasks overhaul");

    // 2. Non-resumed failed subagents render task.error across all color/glyph tiers.
    let mut failed_task = fixture::task(
        "task_fail",
        "ses_1",
        "ses_fail",
        "run checks",
        TaskStatus::Failed,
        1_000.0,
        2_000.0,
    );
    failed_task.slug = Some("checker".into());
    failed_task.error = Some("provider returned HTTP 500".into());
    failed_task.result = None;
    let mut waiting_task = fixture::task(
        "task_wait",
        "ses_1",
        "ses_wait",
        "ask operator",
        TaskStatus::Waiting,
        1_000.0,
        200_000.0,
    );
    waiting_task.slug = Some("asker".into());
    let mut fresh_running = fixture::task(
        "task_run",
        "ses_1",
        "ses_run",
        "active scan",
        TaskStatus::Running,
        1_000.0,
        250_000.0,
    );
    fresh_running.slug = Some("scanner".into());

    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_spawn",
            900.0,
            1_050.0,
            vec![fixture::tool_completed(
                "call_fail",
                "agent",
                serde_json::json!({ "description": "run checks" }),
                "started",
                950.0,
                1_000.0,
            )],
        )],
    );
    failed_task.call_id = Some("call_fail".into());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![failed_task, waiting_task, fresh_running],
        },
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_wait", Some("ses_1"), 200_000.0))),
    );
    state
        .sessions
        .set_status("ses_wait", SessionStatus::Running);

    let blocks = state.blocks();
    let subs = plasma_tui::transcript::subagents(&state.tasks, state.active_session());
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let mut renderer = plasma_tui::transcript::Renderer::new(Theme::new(color, glyph));
            let plan = renderer.plan(&blocks, &subs, false, 3_000.0, 90);
            let rendered: String = plasma_tui::transcript::commit_lines(&plan)
                .iter()
                .chain(plasma_tui::transcript::tail_lines(&plan).iter())
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                rendered.contains("provider returned HTTP 500"),
                "failed subagent error missing for {color:?}/{glyph:?}: {rendered}"
            );
        }
    }

    // 3. tasks_loaded seeds last_progress so a 4-minute-old task updated 10s ago is NOT stalled.
    update(&mut state, Msg::Tick { now: 260_000.0 });
    let panel = agents::panel(&state);
    let scanner = panel
        .agents
        .iter()
        .find(|row| row.session_id.as_deref() == Some("ses_run"))
        .ok_or("scanner missing")?;
    assert!(
        scanner.last_progress.is_some_and(|p| p >= 250_000.0),
        "expected seeded progress: {scanner:?}"
    );

    // 4. `/tasks` preserves Waiting even when summary is Running, works inside a child session,
    //    and supports `x` (stop) and `r` (restart).
    let rows_from_root = agent_rows(&state);
    let wait_row = rows_from_root
        .iter()
        .find(|row| row.id == "ses_wait")
        .ok_or("ses_wait missing")?;
    assert_eq!(wait_row.state, RowState::Waiting);

    // Switch into child session: `/tasks` still shows the tree rooted at ses_1!
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_wait".into(),
        },
    );
    let rows_from_child = agent_rows(&state);
    assert!(rows_from_child.iter().any(|row| row.id == "ses_fail"));
    assert!(rows_from_child.iter().any(|row| row.id == "ses_wait"));

    let push_effects = update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Agents,
        },
    );
    assert!(
        push_effects
            .iter()
            .any(|e| matches!(e, Effect::FetchTasks { session_id } if session_id == "ses_1")),
        "opening /tasks must fetch root tasks: {push_effects:?}"
    );

    // Select the failed task and press 'r' to restart it.
    let fail_idx = rows_from_child
        .iter()
        .position(|row| row.id == "ses_fail")
        .ok_or("ses_fail index missing")?;
    for _ in 0..fail_idx {
        update(&mut state, Msg::OverlayMove { delta: 1 });
    }
    let restart_effects = update(&mut state, Msg::OverlayKey { key: 'r' });
    assert!(
        restart_effects
            .iter()
            .any(|e| matches!(e, Effect::RestartTask { task_id } if task_id == "task_fail")),
        "expected RestartTask effect: {restart_effects:?}"
    );

    // 5. Blocking child question shows human agent name instead of raw UUID.
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".into(),
        },
    );
    let mut form = fixture::form("frm_child", "Deploy target", "env");
    form.session_id = "ses_wait".into();
    state.requests.queue_form(form);
    let zone: String = plasma_tui::overlays::request_zone_for_state(
        &state,
        80,
        10,
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks),
    )
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    assert!(zone.contains("asker"), "expected agent name: {zone}");
    assert!(!zone.contains("ses_wait"), "raw UUID leaked: {zone}");

    // 6. active_child ignores completed historical children while returning waiting/running ones.
    assert_eq!(
        plasma_tui::transcript::active_child(&state).as_deref(),
        Some("ses_wait")
    );
    Ok(())
}
