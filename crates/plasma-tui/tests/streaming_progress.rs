mod common;

use plasma_protocol::TaskStatus;
use plasma_tui::agents;
use plasma_tui::layout;
use plasma_tui::runtime::{Screen, fullscreen_tail, render_screen, tick_redraws};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{AppState, Msg, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::text::Line;
use serde_json::{Value, json};

#[test]
fn streamed_text_and_progress_reach_the_inline_screen_before_completion()
-> Result<(), Box<dyn std::error::Error>> {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let mut state = common::ready();
            common::load(
                &mut state,
                vec![common::user("msg_u", "check this", 1000.0)],
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "started",
                    "session.execution.started",
                    1001.0,
                    json!({ "sessionID": "ses_1" }),
                ))),
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "step",
                    "session.step.started",
                    1002.0,
                    json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "agent": "build",
                    "model": { "id": "m", "providerID": "p" }, "started": 1002.0 }),
                ))),
            );
            let mut renderer = Renderer::new(theme);
            let mut terminal = Terminal::new(TestBackend::new(80, layout::inline_height(24)))?;
            for (index, (delta, activity_words)) in [
                ("", ""),
                ("Hello", "drafting the greeting"),
                (" world", "drafting the greeting"),
            ]
            .iter()
            .enumerate()
            {
                if !activity_words.is_empty() {
                    state
                        .activity
                        .insert("ses_1".to_string(), (*activity_words).to_string());
                }
                if index == 1 {
                    update(
                        &mut state,
                        Msg::Event(Box::new(common::event(
                            "text",
                            "session.text.started",
                            1003.0,
                            json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0 }),
                        ))),
                    );
                }
                if !delta.is_empty() {
                    update(
                        &mut state,
                        Msg::Event(Box::new(common::event(
                            &format!("delta_{index}"),
                            "session.text.delta",
                            1004.0 + index as f64,
                            json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0, "delta": delta }),
                        ))),
                    );
                }
                let plan = renderer.plan(&state.blocks(), &[], true, 5000.0, 80);
                let ids = plan
                    .commit
                    .iter()
                    .map(|row| row.id.clone())
                    .collect::<Vec<_>>();
                renderer.mark_committed(&ids);
                let screen = Screen {
                    tail: transcript::tail_lines(&plan),
                    live: agents::working(&state, 5000.0, "esc", 80, theme),
                    prompt: vec![Line::from("prompt")],
                    ..Screen::default()
                };
                terminal.draw(|frame| render_screen(frame, &screen, theme))?;
                let buffer = terminal.backend().buffer();
                let rows = (0..buffer.area.height)
                    .map(|y| {
                        (0..buffer.area.width)
                            .map(|x| buffer[(x, y)].symbol())
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>();
                let expected = if activity_words.is_empty() {
                    "esc interrupt"
                } else {
                    activity_words
                };
                let live_row = rows.iter().position(|row| row.contains(expected));
                let prompt_row = rows.iter().position(|row| row.contains("prompt"));
                assert!(live_row.is_some() && live_row < prompt_row, "{rows:?}");
                if index > 0 {
                    let text = if index == 1 { "Hello" } else { "Hello world" };
                    assert!(rows.iter().any(|row| row.contains(text)), "{rows:?}");
                }
            }
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "ended",
                    "session.text.ended",
                    5001.0,
                    json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "ordinal": 0, "text": "Hello world" }),
                ))),
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "finished",
                    "session.step.ended",
                    5002.0,
                    json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a", "finish": "stop", "cost": 0.0,
                        "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } } }),
                ))),
            );
            update(
                &mut state,
                Msg::Event(Box::new(common::event(
                    "idle",
                    "session.execution.succeeded",
                    5003.0,
                    json!({ "sessionID": "ses_1" }),
                ))),
            );
            assert!(state.blocks().iter().any(|block| matches!(
                &block.kind,
                plasma_tui_core::BlockKind::Text { text, streaming: false, .. } if text == "Hello world"
            )));
            assert!(agents::working(&state, 5003.0, "esc", 80, theme).is_none());
            let plan = renderer.plan(&state.blocks(), &[], false, 5003.0, 80);
            assert!(transcript::tail_lines(&plan).iter().any(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
                    .contains("Hello world")
            }));
        }
    }
    Ok(())
}

#[test]
fn inline_streaming_commits_long_responses_and_final_answers_without_clipping_or_duplicates()
-> Result<(), Box<dyn std::error::Error>> {
    let plain = |lines: &[Line<'static>]| -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    };

    let mut state = common::ready();
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut renderer = Renderer::new(theme);

    common::load(
        &mut state,
        vec![
            common::user("msg_u1", "explain the plan", 100.0),
            common::assistant(
                "msg_a1",
                101.0,
                102.0,
                vec![common::tool_completed(
                    "call_1",
                    "shell",
                    json!({ "command": "echo ok" }),
                    "ok\n",
                    101.5,
                    102.0,
                )],
            ),
        ],
    );
    update(
        &mut state,
        Msg::Event(Box::new(common::event(
            "started",
            "session.execution.started",
            103.0,
            json!({ "sessionID": "ses_1" }),
        ))),
    );
    update(
        &mut state,
        Msg::Event(Box::new(common::event(
            "step",
            "session.step.started",
            104.0,
            json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a2",
                "agent": "build",
                "model": { "id": "m", "providerID": "p" },
                "started": 104.0
            }),
        ))),
    );
    update(
        &mut state,
        Msg::Event(Box::new(common::event(
            "text_start",
            "session.text.started",
            105.0,
            json!({ "sessionID": "ses_1", "assistantMessageID": "msg_a2", "ordinal": 0 }),
        ))),
    );

    let mut committed_all: Vec<String> = Vec::new();
    let chunks = [
        "Paragraph one has important details.\n\n",
        "Paragraph two continues with streaming output.\n\n",
        "Line 01 of long section\nLine 02 of long section\nLine 03 of long section\n",
        "Line 04 of long section\nLine 05 of long section\nLine 06 of long section\n",
        "Line 07 of long section\nLine 08 of long section\nFinal closing sentence.",
    ];
    let mut full_text = String::new();
    for (idx, chunk) in chunks.iter().enumerate() {
        full_text.push_str(chunk);
        update(
            &mut state,
            Msg::Event(Box::new(common::event(
                &format!("delta_{idx}"),
                "session.text.delta",
                110.0 + idx as f64,
                json!({
                    "sessionID": "ses_1",
                    "assistantMessageID": "msg_a2",
                    "ordinal": 0,
                    "delta": chunk
                }),
            ))),
        );
        let plan = renderer.plan_inline_with_keep(
            &state.blocks(),
            &[],
            false,
            110.0 + idx as f64,
            80,
            4,
            4,
        );
        let emitted = plain(&transcript::commit_lines(&plan));
        committed_all.extend(emitted);
        renderer.mark_committed(&plan.commit_ids());
        renderer.mark_streamed(&plan.stream_advances);
        renderer.mark_streamed_rows(&plan.stream_row_advances);
        let tail = plain(&transcript::tail_lines(&plan));
        assert!(
            tail.len() <= 4,
            "streaming tail exceeded 4-row inline budget at step {idx}: len={} tail={tail:?}",
            tail.len()
        );
    }

    update(
        &mut state,
        Msg::Event(Box::new(common::event(
            "text_end",
            "session.text.ended",
            200.0,
            json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a2",
                "ordinal": 0,
                "text": full_text
            }),
        ))),
    );
    update(
        &mut state,
        Msg::Event(Box::new(common::event(
            "step_end",
            "session.step.ended",
            201.0,
            json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_a2",
                "finish": "stop",
                "cost": 0.0,
                "tokens": { "input": 0, "output": 0, "reasoning": 0, "cache": { "read": 0, "write": 0 } }
            }),
        ))),
    );
    update(
        &mut state,
        Msg::Event(Box::new(common::event(
            "idle",
            "session.execution.succeeded",
            202.0,
            json!({ "sessionID": "ses_1" }),
        ))),
    );
    let final_plan = renderer.plan_inline_with_keep(&state.blocks(), &[], false, 202.0, 80, 4, 4);
    committed_all.extend(plain(&transcript::commit_lines(&final_plan)));
    renderer.mark_committed(&final_plan.commit_ids());
    renderer.mark_streamed(&final_plan.stream_advances);
    renderer.mark_streamed_rows(&final_plan.stream_row_advances);
    assert!(
        transcript::tail_lines(&final_plan).is_empty(),
        "final completed response must be fully committed, not trapped in inline tail"
    );

    let joined = committed_all.join("\n");
    for needle in [
        "echo ok",
        "Paragraph one has important details.",
        "Paragraph two continues with streaming output.",
        "Line 01 of long section",
        "Line 05 of long section",
        "Line 08 of long section",
        "Final closing sentence.",
    ] {
        assert_eq!(
            joined.matches(needle).count(),
            1,
            "expected {needle:?} exactly once in committed inline output:\n{joined}"
        );
    }
    Ok(())
}

#[test]
fn inline_streaming_commits_long_markdown_lists_and_open_code_fences_progressively()
-> Result<(), Box<dyn std::error::Error>> {
    let plain = |lines: &[Line<'static>]| -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    };

    for (case, chunks, needles) in [
        (
            "bullet_list",
            (0..6)
                .map(|g| {
                    let a = g * 2 + 1;
                    let b = g * 2 + 2;
                    format!(
                        "- **Item {a:02}**: check `module_{a:02}`\n- **Item {b:02}**: check `module_{b:02}`\n"
                    )
                })
                .collect::<Vec<_>>(),
            (1..=12)
                .map(|n| format!("Item {n:02}: check module_{n:02}"))
                .collect::<Vec<_>>(),
        ),
        (
            "open_code_fence",
            {
                let mut parts = vec![
                    "```rust\nfn line_01() {}\nfn line_02() {}\nfn line_03() {}\nfn line_04() {}\n"
                        .to_string(),
                ];
                for chunk in 1..5 {
                    let start = chunk * 4 + 1;
                    parts.push(format!(
                        "fn line_{:02}() {{}}\nfn line_{:02}() {{}}\nfn line_{:02}() {{}}\nfn line_{:02}() {{}}\n",
                        start,
                        start + 1,
                        start + 2,
                        start + 3
                    ));
                }
                parts.push("```".to_string());
                parts
            },
            (1..=20)
                .map(|n| format!("fn line_{n:02}() {{}}"))
                .collect::<Vec<_>>(),
        ),
    ] {
        let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
        let mut renderer = Renderer::new(theme);
        let mut text = String::new();
        let mut committed = Vec::new();
        let mut streamed_before_end = false;

        for (step, chunk) in chunks.iter().enumerate() {
            text.push_str(chunk);
            let block = std::sync::Arc::new(plasma_tui_core::Block {
                id: plasma_tui_core::BlockId::new(case, 0),
                kind: plasma_tui_core::BlockKind::Text {
                    text: text.clone(),
                    streaming: true,
                },
                complete: false,
                version: (step + 1) as u64,
            });
            let plan = renderer.plan_inline_with_keep(&[block], &[], false, 100.0 + step as f64, 80, 4, 4);
            if !plan.stream_commit.is_empty() {
                streamed_before_end = true;
            }
            committed.extend(plain(&transcript::commit_lines(&plan)));
            renderer.mark_committed(&plan.commit_ids());
            renderer.mark_streamed(&plan.stream_advances);
            renderer.mark_streamed_rows(&plan.stream_row_advances);
            let tail = plain(&transcript::tail_lines(&plan));
            assert!(
                tail.len() <= 4,
                "{case} step {step} exceeded budget 4: len={} tail={tail:?}",
                tail.len()
            );
        }
        assert!(
            streamed_before_end,
            "{case} did not commit progressively while streaming"
        );

        let complete_block = std::sync::Arc::new(plasma_tui_core::Block {
            id: plasma_tui_core::BlockId::new(case, 0),
            kind: plasma_tui_core::BlockKind::Text {
                text,
                streaming: false,
            },
            complete: true,
            version: 99,
        });
        let final_plan = renderer.plan_inline_with_keep(&[complete_block], &[], false, 200.0, 80, 4, 4);
        committed.extend(plain(&transcript::commit_lines(&final_plan)));
        renderer.mark_committed(&final_plan.commit_ids());
        renderer.mark_streamed(&final_plan.stream_advances);
        renderer.mark_streamed_rows(&final_plan.stream_row_advances);
        assert!(
            transcript::tail_lines(&final_plan).is_empty(),
            "{case}: final completed block must leave empty inline tail"
        );
        let joined = committed.join("\n");
        for needle in &needles {
            assert_eq!(
                joined.matches(needle.as_str()).count(),
                1,
                "{case}: expected {needle:?} once in:\n{joined}"
            );
        }
    }
    Ok(())
}

#[test]
fn inline_scrollback_keeps_streamed_explanations_under_their_list_item() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut renderer = Renderer::new(theme);
    let mut text = String::new();
    let mut committed = Vec::new();
    let mut version = 0;
    let mut advance = |text: &str, complete: bool| {
        version += 1;
        let block = std::sync::Arc::new(plasma_tui_core::Block {
            id: plasma_tui_core::BlockId::new("steps", 0),
            kind: plasma_tui_core::BlockKind::Text {
                text: text.to_string(),
                streaming: !complete,
            },
            complete,
            version,
        });
        let plan = renderer.plan_inline_with_keep(&[block], &[], false, 100.0, 80, 2, 2);
        committed.extend(
            transcript::commit_lines(&plan)
                .iter()
                .map(ToString::to_string)
                .filter(|row| !row.trim().is_empty()),
        );
        renderer.mark_committed(&plan.commit_ids());
        renderer.mark_streamed(&plan.stream_advances);
        renderer.mark_streamed_rows(&plan.stream_row_advances);
    };

    for n in 1..=9 {
        let (number, title) = (format!("{n}."), format!(" {n}**"));
        for delta in [
            number.as_str(),
            " **Step",
            title.as_str(),
            "\n\n",
            "  ",
            " Explain",
            " why",
            " this",
            " step",
            " matters.",
            "\n\n",
            "  ",
            " -",
            " check",
            " the",
            " result",
            "\n\n",
        ] {
            text.push_str(delta);
            advance(&text, false);
        }
    }
    advance(&text, true);

    let expected = (1..=9)
        .flat_map(|n| {
            [
                format!("   {n}. Step {n}"),
                "      Explain why this step matters.".to_string(),
                "      • check the result".to_string(),
            ]
        })
        .collect::<Vec<_>>();
    assert_eq!(committed, expected);
}

#[test]
fn inline_streaming_overflow_commits_to_keep_budget_and_ignores_incomplete_subagent() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut renderer = Renderer::new(theme);
    let list_10 = (1..=10)
        .map(|n| format!("- **Row {n:02}** with `code`"))
        .collect::<Vec<_>>()
        .join("\n");
    let block = std::sync::Arc::new(plasma_tui_core::Block {
        id: plasma_tui_core::BlockId::new("keep_test", 0),
        kind: plasma_tui_core::BlockKind::Text {
            text: list_10,
            streaming: true,
        },
        complete: false,
        version: 1,
    });
    let plan = renderer.plan_inline_with_keep(&[block], &[], false, 100.0, 80, 8, 4);
    assert_eq!(plan.stream_commit.len(), 6);
    assert_eq!(transcript::tail_lines(&plan).len(), 4);

    let mut sub_renderer = Renderer::new(theme);
    let task = common::task(
        "task_1",
        "ses_1",
        "ses_sub",
        "checking",
        plasma_protocol::TaskStatus::Running,
        90.0,
        0.0,
    );
    let subagent = transcript::SubagentBlock {
        id: plasma_tui_core::BlockId::new("sub_1", 0),
        name: "worker".into(),
        task: &task,
    };
    let text = (1..=10)
        .map(|n| format!("- **Step {n:02}** detail"))
        .collect::<Vec<_>>()
        .join("\n");
    let streaming_text = std::sync::Arc::new(plasma_tui_core::Block {
        id: plasma_tui_core::BlockId::new("after_sub", 1),
        kind: plasma_tui_core::BlockKind::Text {
            text,
            streaming: true,
        },
        complete: false,
        version: 1,
    });
    let plan =
        sub_renderer.plan_inline_with_keep(&[streaming_text], &[subagent], false, 110.0, 80, 4, 4);
    assert!(
        !plan.stream_commit.is_empty(),
        "incomplete subagent must not block later streaming text from committing"
    );
}

type Test = Result<(), Box<dyn std::error::Error>>;

fn send(state: &mut AppState, kind: &str, at: f64, mut data: Value) {
    data["sessionID"] = json!("ses_1");
    let id = format!("{kind}_{at}");
    update(
        state,
        Msg::Event(Box::new(common::event(&id, kind, at, data))),
    );
}

fn step(state: &mut AppState, kind: &str, at: f64, mut data: Value) {
    data["assistantMessageID"] = json!("msg_a");
    send(state, kind, at, data);
}

fn begin(state: &mut AppState) {
    send(state, "session.execution.started", 1_000.0, json!({}));
    step(
        state,
        "session.step.started",
        1_100.0,
        json!({ "model": { "id": "m", "providerID": "fake" }, "started": 1_100.0 }),
    );
}

fn compaction(state: &mut AppState, at: f64, status: &str) {
    send(
        state,
        "session.compaction.updated",
        at,
        json!({ "message": {
            "type": "compaction", "id": "msg_c", "time": { "created": at }, "status": status
        } }),
    );
}

fn live_row(
    state: &AppState,
    now: f64,
    width: u16,
    theme: Theme,
) -> Result<Line<'static>, Box<dyn std::error::Error>> {
    Ok(agents::working(state, now, "esc", width, theme).ok_or("working line")?)
}

fn row_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn every_phase_of_a_turn_has_a_word_and_waits_outrank_the_model_phrase() -> Test {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut state = common::ready();
    common::load(&mut state, vec![common::user("msg_u", "go", 900.0)]);
    let shows = |state: &AppState, words: &str| -> Test {
        let text = row_text(&live_row(state, 2_000.0, 100, theme)?);
        assert!(text.contains(&format!(" {words}  1.0s  esc")), "{text:?}");
        Ok(())
    };
    let tool = |id: &str, name: &str| json!({ "id": id, "name": name });
    let called = |id: &str| json!({ "id": id, "input": {}, "executed": true });

    send(&mut state, "session.execution.started", 1_000.0, json!({}));
    shows(&state, "starting")?;
    begin(&mut state);
    shows(&state, "waiting for fake")?;
    let part = json!({ "ordinal": 0 });
    step(
        &mut state,
        "session.reasoning.started",
        1_200.0,
        part.clone(),
    );
    shows(&state, "thinking")?;
    step(&mut state, "session.text.started", 1_300.0, part);
    shows(&state, "writing")?;
    step(
        &mut state,
        "session.tool.input.started",
        1_400.0,
        tool("c1", "shell"),
    );
    shows(&state, "preparing shell")?;
    step(&mut state, "session.tool.called", 1_500.0, called("c1"));
    shows(&state, "running shell")?;
    let content = json!({ "id": "c1", "content": [], "executed": true });
    step(&mut state, "session.tool.success", 1_600.0, content);
    shows(&state, "waiting for fake")?;
    step(
        &mut state,
        "session.tool.input.started",
        1_700.0,
        tool("c2", "question"),
    );
    step(&mut state, "session.tool.called", 1_700.0, called("c2"));
    shows(&state, "waiting for you")?;

    send(
        &mut state,
        "session.activity",
        1_800.0,
        json!({ "text": "fixing the parser" }),
    );
    shows(&state, "fixing the parser")?;
    compaction(&mut state, 1_800.0, "running");
    shows(&state, "compacting")?;
    step(
        &mut state,
        "session.tool.progress",
        1_900.0,
        json!({ "id": "c2", "metadata": { "queued": true } }),
    );
    shows(&state, "queued for resources")?;
    send(
        &mut state,
        "session.status",
        2_000.0,
        json!({ "status": { "type": "retry" } }),
    );
    shows(&state, "retrying")
}

#[test]
fn a_silent_provider_shows_a_counter_until_the_next_delta() -> Test {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let mut state = common::ready();
            begin(&mut state);
            let delta = json!({ "ordinal": 0, "delta": "Hello" });
            step(
                &mut state,
                "session.text.started",
                2_000.0,
                json!({ "ordinal": 0 }),
            );
            step(&mut state, "session.text.delta", 2_000.0, delta.clone());
            send(
                &mut state,
                "session.activity",
                13_000.0,
                json!({ "text": "writing the long answer" }),
            );
            for width in [24u16, 32, 40, 48, 50, 60] {
                let line = live_row(&state, 14_000.0, width, theme)?;
                let text = row_text(&line);
                assert!(layout::measured(&line) <= usize::from(width), "{text:?}");
                assert!(text.contains("13s  esc interrupt"), "{width}: {text:?}");
                assert!(glyph == GlyphTier::Blocks || text.is_ascii(), "{text:?}");
                let silence = line
                    .spans
                    .iter()
                    .find(|span| span.content == "no output for 12s");
                assert_eq!(silence.is_some(), width >= 40, "{width}: {text:?}");
                if let Some(silence) = silence {
                    assert_eq!(silence.style, theme.style(TextRole::Warning));
                }
                if width >= 50 {
                    let joint = format!(" {} no output for 12s", theme.separator());
                    assert!(text.contains("wri") && text.contains(&joint), "{text:?}");
                }
            }

            let quiet = |state: &AppState, now: f64| -> Test {
                let text = row_text(&live_row(state, now, 100, theme)?);
                assert!(!text.contains("no output"), "{text:?}");
                Ok(())
            };
            step(&mut state, "session.text.delta", 14_000.0, delta);
            quiet(&state, 14_100.0)?;
            compaction(&mut state, 14_200.0, "running");
            quiet(&state, 40_000.0)?;
            compaction(&mut state, 40_000.0, "completed");
            let tool = json!({ "id": "c1", "name": "write" });
            step(&mut state, "session.tool.input.started", 40_000.0, tool);
            quiet(&state, 60_000.0)?;
            let called = json!({ "id": "c1", "input": {}, "executed": true });
            step(&mut state, "session.tool.called", 60_000.0, called);
            quiet(&state, 90_000.0)?;
        }
    }
    Ok(())
}

#[test]
fn a_turn_without_a_prompt_starts_its_clock_at_zero_in_both_rows() -> Test {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut state = common::ready();
    common::load(&mut state, vec![common::user("msg_u", "go", 1_000.0)]);
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![common::task(
                "tsk_1",
                "ses_1",
                "ses_child",
                "explore",
                TaskStatus::Running,
                1_000.0,
                1_000.0,
            )],
        },
    );
    send(&mut state, "session.execution.started", 26_000.0, json!({}));
    let text = row_text(&live_row(&state, 26_000.0, 80, theme)?);
    assert!(text.contains("starting  0.0s  esc interrupt"), "{text:?}");
    let panel = agents::panel(&state);
    assert_eq!(
        (panel.agents[0].name.as_str(), panel.agents[0].started),
        ("main", Some(26_000.0))
    );
    Ok(())
}

fn fullscreen_frame(
    state: &mut AppState,
    renderer: &mut Renderer,
    (width, height): (u16, u16),
    now: f64,
    theme: Theme,
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let live = agents::working(state, now, "esc", width, theme)
        .or_else(|| agents::finished_line(state, width, theme));
    let area = Rect::new(0, 0, width, height);
    let view = layout::viewport_with_pending(area, 1, 0, live.is_some(), 0, 0);
    let rows = usize::from(view.tail.height);
    let tail = fullscreen_tail(renderer, state, now, width, rows);
    let screen = Screen {
        tail: tail.lines,
        tail_from_top: tail.rows <= rows,
        live,
        prompt: vec![Line::from("prompt")],
        ..Screen::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(width, height))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
    let buffer = terminal.backend().buffer();
    Ok((0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect())
}

#[test]
fn a_finished_turn_keeps_its_row_until_the_next_prompt() -> Test {
    let text = (0..40)
        .map(|n| format!("Paragraph number {n:02}."))
        .collect::<Vec<_>>()
        .join("\n\n");
    let part = |extra: Value| {
        let mut data = json!({ "ordinal": 0 });
        if let (Some(data), Some(extra)) = (data.as_object_mut(), extra.as_object()) {
            data.extend(extra.clone());
        }
        data
    };
    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            for size in [(80, 24), (200, 50)] {
                let theme = Theme::new(color, glyph);
                let finished = |state: &AppState| agents::finished_line(state, size.0, theme);
                let mut state = common::ready();
                let mut renderer = Renderer::new(theme);
                assert_eq!(finished(&state), None);

                begin(&mut state);
                step(&mut state, "session.text.started", 1_200.0, part(json!({})));
                step(
                    &mut state,
                    "session.text.delta",
                    1_300.0,
                    part(json!({ "delta": text })),
                );
                let called = json!({ "id": "c1", "input": {}, "executed": true });
                step(&mut state, "session.tool.called", 1_400.0, called.clone());
                step(&mut state, "session.tool.called", 1_500.0, called);
                assert_eq!(finished(&state), None);
                let streaming = fullscreen_frame(&mut state, &mut renderer, size, 42_000.0, theme)?;

                step(
                    &mut state,
                    "session.text.ended",
                    42_000.0,
                    part(json!({ "text": text })),
                );
                send(
                    &mut state,
                    "session.execution.succeeded",
                    42_000.0,
                    json!({}),
                );
                send(&mut state, "session.idle", 42_000.0, json!({}));
                let settled = fullscreen_frame(&mut state, &mut renderer, size, 42_000.0, theme)?;
                let line = finished(&state).ok_or("closing line")?;
                let joint = theme.separator();
                assert_eq!(
                    row_text(&line),
                    format!(" {} 41s {joint} 1 tool", theme.check())
                );
                assert!(
                    line.spans
                        .iter()
                        .all(|span| span.style == theme.style(TextRole::Faint))
                );
                let row = settled
                    .iter()
                    .position(|row| row.starts_with(&row_text(&line)))
                    .ok_or("closing row")?;
                assert!(streaming[row].contains("esc interrupt"), "{streaming:#?}");
                assert!(settled[..row].iter().any(|row| row.contains("number 39")));
                assert_eq!(streaming[..row], settled[..row]);
                assert!(!tick_redraws(&state));

                state.composer.set_draft("next");
                update(&mut state, Msg::SubmitPrompt);
                assert_eq!(finished(&state), None);
                assert!(agents::working(&state, 42_000.0, "esc", size.0, theme).is_some());
            }
            let theme = Theme::new(color, glyph);
            let mut state = common::ready();
            begin(&mut state);
            send(&mut state, "session.execution.failed", 3_000.0, json!({}));
            let line = agents::finished_line(&state, 80, theme).ok_or("failed line")?;
            assert_eq!(row_text(&line), format!(" {} 2.0s", theme.cross()));
        }
    }
    Ok(())
}
