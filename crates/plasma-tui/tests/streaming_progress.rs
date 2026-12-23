mod common;

use plasma_tui::agents;
use plasma_tui::layout;
use plasma_tui::runtime::{Screen, render_screen};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{Msg, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::text::Line;
use serde_json::json;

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
        let plan = renderer.plan_inline(&state.blocks(), &[], false, 110.0 + idx as f64, 80, 4);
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
    let final_plan = renderer.plan_inline(&state.blocks(), &[], false, 202.0, 80, 4);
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
            let plan = renderer.plan_inline(&[block], &[], false, 100.0 + step as f64, 80, 4);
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
        let final_plan = renderer.plan_inline(&[complete_block], &[], false, 200.0, 80, 4);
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
        let plan = renderer.plan_inline(&[block], &[], false, 100.0, 80, 2);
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
    let plan = sub_renderer.plan_inline(&[streaming_text], &[subagent], false, 110.0, 80, 4);
    assert!(
        !plan.stream_commit.is_empty(),
        "incomplete subagent must not block later streaming text from committing"
    );
}
