mod common;

use common as fixture;
use plasma_protocol::TaskStatus;
use plasma_tui::layout::measured;
use plasma_tui::markdown::Markdown;
use plasma_tui::overlays::request_zone;
use plasma_tui::sanitise::sanitise;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{Block, BlockId, BlockKind, Msg, SessionStatus, update};
use serde_json::json;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
}

fn line_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn all_text(lines: &[ratatui::text::Line<'static>]) -> String {
    lines.iter().map(line_text).collect::<Vec<_>>().join("\n")
}

fn assert_no_controls(lines: &[ratatui::text::Line<'static>]) {
    for line in lines {
        let text = line_text(line);
        assert!(
            !text.chars().any(|ch| {
                let code = u32::from(ch);
                ch == '\u{1b}' || code < 0x20 || code == 0x7f || (0x80..=0x9f).contains(&code)
            }),
            "control byte reached a cell: {text:?}"
        );
    }
}

#[test]
fn tools_use_the_viewport_but_conversation_keeps_its_prose_width() -> Test {
    let wide = format!("{} END", "界".repeat(63));
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", &wide, 900.0),
            fixture::assistant(
                "msg_a",
                1_000.0,
                2_000.0,
                vec![
                    fixture::reasoning(&wide, 1_000.0, 1_100.0),
                    fixture::tool_completed(
                        "shell",
                        "shell",
                        json!({ "command": wide }),
                        &wide,
                        1_100.0,
                        1_200.0,
                    ),
                    fixture::tool_completed(
                        "mcp",
                        "mcp__test__example",
                        json!({}),
                        &wide,
                        1_200.0,
                        1_300.0,
                    ),
                    fixture::tool_completed(
                        "read",
                        "read",
                        json!({ "path": wide }),
                        &wide,
                        1_300.0,
                        1_400.0,
                    ),
                    fixture::text(&wide),
                ],
            ),
        ],
    );
    state
        .transcript
        .append_notice("ses_1", 2_100.0, &format!("$ {wide}"));
    let blocks = state.blocks();
    let mut renderer = Renderer::new(theme());
    renderer.set_expand_all(true);
    for block in &blocks {
        let item = transcript::Item::Block(block);
        let broad = renderer.render_item(item.clone(), 5_000.0, 160);
        let narrow = renderer.render_item(item, 5_000.0, 40);
        assert!(
            narrow.iter().all(|line| measured(line) <= 40),
            "{}",
            all_text(&narrow)
        );
        match block.kind {
            BlockKind::User { .. } | BlockKind::Text { .. } | BlockKind::Reasoning { .. } => {
                assert!(broad.len() > 1);
                assert!(broad.iter().all(|line| measured(line) <= 123));
            }
            BlockKind::ToolRun(_) | BlockKind::Notice { .. } => {
                let count = if matches!(block.kind, BlockKind::ToolRun(_)) {
                    5
                } else {
                    1
                };
                assert_eq!(
                    all_text(&broad).matches(&wide).count(),
                    count,
                    "{}",
                    all_text(&broad)
                );
                assert_eq!(
                    all_text(&narrow).matches("END").count(),
                    count,
                    "{}",
                    all_text(&narrow)
                );
            }
            _ => {}
        }
    }

    let run = blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::ToolRun(_)))
        .ok_or("no tool run")?;
    renderer.set_expand_all(false);
    renderer.set_compact(false);
    let item = transcript::Item::Block(run);
    let broad = renderer.render_item(item.clone(), 5_000.0, 140);
    let narrow = renderer.render_item(item, 5_000.0, 40);
    for (rows, visible) in [(&broad, true), (&narrow, false)] {
        let previews: Vec<_> = rows
            .iter()
            .map(line_text)
            .filter(|line| line.contains(theme().elbow()))
            .collect();
        assert_eq!(previews.len(), 2, "{previews:?}");
        assert!(
            previews.iter().all(|line| line.contains("END") == visible),
            "{previews:?}"
        );
    }
    Ok(())
}

#[test]
fn expanded_tool_strips_and_subagent_results_reflow_on_resize() {
    let text = format!("{} END", "界".repeat(53));
    let mut task = fixture::task(
        "child",
        "ses_1",
        "ses_child",
        &text,
        TaskStatus::Completed,
        1_000.0,
        2_000.0,
    );
    task.result = Some(format!("**{text}**"));
    let child = transcript::SubagentBlock {
        id: BlockId::new("child", 0),
        name: "explore".into(),
        task: &task,
    };
    let blocks = [
        BlockKind::Skill {
            name: "example".into(),
            body: text.clone(),
        },
        BlockKind::TaskNote {
            text: "task complete".into(),
            status: TaskStatus::Completed,
            body: text.clone(),
        },
        BlockKind::Injection {
            text: "context".into(),
            body: text.clone(),
        },
        BlockKind::McpFailed {
            server: "test".into(),
            reason: text.clone(),
        },
    ];
    let blocks: Vec<_> = blocks
        .into_iter()
        .enumerate()
        .map(|(index, kind)| Block {
            id: BlockId::new("strip", index),
            kind,
            complete: true,
            version: 0,
        })
        .collect();
    let mut renderer = Renderer::new(theme());
    renderer.set_expand_all(true);
    for item in blocks
        .iter()
        .map(transcript::Item::Block)
        .chain([transcript::Item::Subagent(&child)])
    {
        let broad = renderer.render_item(item.clone(), 5_000.0, 140);
        let narrow = renderer.render_item(item, 5_000.0, 40);
        assert!(
            broad.iter().any(|row| line_text(row).contains(&text)),
            "{}",
            all_text(&broad)
        );
        assert!(
            narrow.iter().all(|line| measured(line) <= 40),
            "{}",
            all_text(&narrow)
        );
        assert!(narrow.len() > broad.len());
    }
}

#[test]
fn a_finished_answer_commits_the_preceding_tool_run_once() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "add retry backoff", 1_000.0),
            fixture::assistant(
                "msg_a",
                1_100.0,
                2_500.0,
                vec![
                    fixture::text("Retry now waits on the response."),
                    fixture::tool_completed(
                        "call_1",
                        "read",
                        json!({ "path": "src/upload.ts" }),
                        "fn upload() {}",
                        1_200.0,
                        1_500.0,
                    ),
                    fixture::text("The header parse lives in client.ts."),
                ],
            ),
        ],
    );
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let mut renderer = Renderer::new(Theme::new(color, glyph));
            let mut blocks = state.blocks();
            let plan = renderer.plan(&blocks, &[], false, 5_000.0, 80);
            let committed = all_text(&transcript::commit_lines(&plan));
            assert!(committed.contains("add retry backoff"));
            assert!(committed.contains("Retry now waits"));
            assert!(committed.contains("read src/upload.ts"));
            assert!(!committed.contains("The header parse lives in client.ts."));
            assert_eq!(plan.tail.len(), 1);
            assert!(
                all_text(&transcript::tail_lines(&plan))
                    .contains("The header parse lives in client.ts.")
            );

            renderer.mark_committed(&plan.commit_ids());
            let settled = renderer.plan(&blocks, &[], false, 5_100.0, 60);
            assert!(settled.commit.is_empty());
            assert_eq!(settled.tail.len(), 1);
            assert!(
                all_text(&transcript::tail_lines(&settled))
                    .contains("The header parse lives in client.ts.")
            );

            blocks.push(std::sync::Arc::new(plasma_tui_core::Block {
                id: plasma_tui_core::BlockId::new("msg_task", 0),
                kind: BlockKind::TaskNote {
                    text: "old background task".into(),
                    status: TaskStatus::Completed,
                    body: "finished".into(),
                },
                complete: true,
                version: 0,
            }));
            let late = renderer.plan(&blocks, &[], false, 5_200.0, 60);
            assert!(late.commit.is_empty());
            assert_eq!(late.tail[0].id, settled.tail[0].id);
            assert_eq!(late.tail[0].lines, settled.tail[0].lines);

            blocks.push(std::sync::Arc::new(plasma_tui_core::Block {
                id: plasma_tui_core::BlockId::new("msg_next", 0),
                kind: BlockKind::User {
                    text: "next question".into(),
                },
                complete: true,
                version: 0,
            }));
            let next = renderer.plan(&blocks, &[], false, 6_000.0, 80);
            assert!(next.tail.is_empty());
            let committed = all_text(&transcript::commit_lines(&next));
            assert_eq!(
                committed
                    .matches("The header parse lives in client.ts.")
                    .count(),
                1
            );
            assert!(!committed.contains("read src/upload.ts"));
            renderer.mark_committed(&next.commit_ids());
            let repeated = renderer.plan(&blocks, &[], false, 6_100.0, 80);
            assert!(repeated.commit.is_empty());
            assert!(repeated.tail.is_empty());
        }
    }
    Ok(())
}

#[test]
fn a_long_final_answer_stays_live_until_the_next_prompt_without_losing_rows() -> Test {
    let mut state = fixture::ready();
    let answer = (0..120)
        .map(|row| format!("Final answer row {row}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "summarize the results", 1_000.0),
            fixture::assistant(
                "msg_a",
                1_100.0,
                2_500.0,
                vec![
                    fixture::tool_completed(
                        "call_1",
                        "read",
                        json!({ "path": "results.txt" }),
                        "results",
                        1_200.0,
                        1_500.0,
                    ),
                    fixture::text(&answer),
                ],
            ),
        ],
    );
    let mut renderer = Renderer::new(theme());
    let mut blocks = state.blocks();
    let plan = renderer.plan(&blocks, &[], false, 5_000.0, 40);
    let live = all_text(&transcript::tail_lines(&plan));
    for row in 0..120 {
        assert!(live.contains(&format!("Final answer row {row}")));
    }
    renderer.mark_committed(&plan.commit_ids());
    let settled = renderer.plan(&blocks, &[], false, 5_100.0, 40);
    assert!(settled.commit.is_empty());
    assert_eq!(
        transcript::tail_lines(&settled),
        transcript::tail_lines(&plan)
    );
    blocks.push(std::sync::Arc::new(plasma_tui_core::Block {
        id: plasma_tui_core::BlockId::new("msg_next", 0),
        kind: BlockKind::User {
            text: "next question".into(),
        },
        complete: true,
        version: 0,
    }));
    let next = renderer.plan(&blocks, &[], false, 6_000.0, 40);
    assert!(next.tail.is_empty());
    let committed = all_text(&transcript::commit_lines(&next));
    for row in 0..120 {
        assert!(committed.contains(&format!("Final answer row {row}")));
    }
    renderer.mark_committed(&next.commit_ids());
    let repeated = renderer.plan(&blocks, &[], false, 6_100.0, 40);
    assert!(repeated.commit.is_empty());
    assert!(repeated.tail.is_empty());
    Ok(())
}

#[test]
fn an_inflight_history_page_cannot_reopen_a_finished_reply() -> Test {
    let tool = fixture::tool_completed("call_1", "read", json!({}), "output", 1_200.0, 1_500.0);
    let finished = fixture::assistant(
        "msg_a",
        1_100.0,
        2_500.0,
        vec![tool.clone(), fixture::text("The final answer.")],
    );
    let mut stale = finished.clone();
    let plasma_protocol::SessionMessage::Assistant(message) = &mut stale else {
        return Err("expected an assistant fixture".into());
    };
    message.content = vec![tool, fixture::text("The final")];
    message.time.completed = None;
    message.finish = None;
    message.cost = None;
    message.tokens = None;

    let mut delayed = fixture::ready();
    let mut live = fixture::ready();
    for client in [&mut delayed, &mut live] {
        fixture::load(client, vec![stale.clone()]);
        let effects = update(
            client,
            Msg::Event(Box::new(fixture::event(
                "evt_reset",
                "stream.reset",
                2_000.0,
                json!(null),
            ))),
        );
        assert!(effects.iter().any(|effect| matches!(
            effect,
            plasma_tui_core::Effect::FetchMessages { session_id, cursor: None, .. }
                if session_id == "ses_1"
        )));
        update(
            client,
            Msg::Event(Box::new(fixture::event(
                "evt_text",
                "session.text.ended",
                2_400.0,
                json!({"sessionID":"ses_1", "assistantMessageID":"msg_a", "ordinal":0, "text":"The final answer."}),
            ))),
        );
        update(
            client,
            Msg::Event(Box::new(fixture::event(
                "evt_step",
                "session.step.ended",
                2_500.0,
                json!({"sessionID":"ses_1", "assistantMessageID":"msg_a", "finish":"stop", "cost":0.02, "tokens":fixture::tokens()}),
            ))),
        );
    }
    fixture::load(&mut delayed, vec![stale]);
    let mut fresh = fixture::ready();
    fixture::load(&mut fresh, vec![finished]);

    for (label, client) in [("live", &live), ("fresh", &fresh), ("delayed", &delayed)] {
        let message = client
            .transcript
            .message("ses_1", "msg_a")
            .ok_or("missing reply")?;
        let plasma_tui_core::transcript::MessageKind::Assistant(assistant) = &message.kind else {
            return Err("expected an assistant reply".into());
        };
        assert_eq!(assistant.completed, Some(2_500.0), "{label}");
        assert_eq!(
            assistant.finish,
            Some(plasma_protocol::FinishReason::Stop),
            "{label}"
        );
        assert_eq!(assistant.cost, Some(0.02), "{label}");
        assert_eq!(
            assistant.tokens.as_ref().map(|tokens| tokens.output),
            Some(fixture::tokens().output),
            "{label}"
        );
        let blocks = client.blocks();
        assert!(blocks.iter().any(|block| {
            block.complete && matches!(&block.kind, BlockKind::Text { text, .. } if text == "The final answer.")
        }), "the final text must stay complete after a stale page");
        for width in [40, 80] {
            let plan = Renderer::new(theme()).plan(&blocks, &[], false, 5_000.0, width);
            assert_eq!(plan.commit.len(), 1, "the finished tool run can commit");
            assert_eq!(
                all_text(&transcript::tail_lines(&plan))
                    .matches("The final answer.")
                    .count(),
                1
            );
        }
    }
    Ok(())
}

#[test]
fn a_streaming_answer_keeps_its_tool_run_live_until_it_finishes() -> Test {
    let mut state = fixture::ready();
    let mut answer = fixture::assistant(
        "msg_a",
        1_100.0,
        2_500.0,
        vec![
            fixture::tool_completed(
                "call_1",
                "read",
                json!({ "path": "results.txt" }),
                "results",
                1_200.0,
                1_500.0,
            ),
            fixture::text("The final answer is streaming."),
        ],
    );
    if let plasma_protocol::SessionMessage::Assistant(message) = &mut answer {
        message.time.completed = None;
        message.finish = None;
    }
    fixture::load(&mut state, vec![answer]);
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    assert!(plan.commit.is_empty());
    let tail = all_text(&transcript::tail_lines(&plan));
    assert!(tail.contains("read results.txt"));
    assert!(tail.contains("The final answer is streaming."));
    Ok(())
}

#[test]
fn committed_rows_are_read_only_and_an_expanded_call_reads_the_source() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_100.0,
            2_500.0,
            vec![fixture::tool_completed(
                "call_1",
                "read",
                json!({ "path": "src/upload.ts" }),
                "first output",
                1_200.0,
                1_500.0,
            )],
        )],
    );
    let blocks = state.blocks();
    let run = blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::ToolRun(_)))
        .map(|block| block.id.clone())
        .ok_or("the fixture has a tool run")?;
    let mut renderer = Renderer::new(theme());
    renderer.mark_committed(std::slice::from_ref(&run));

    for (id, kind, at) in [
        ("evt_late_called", "session.tool.called", 4_900.0),
        ("evt_late", "session.tool.success", 5_000.0),
    ] {
        update(
            &mut state,
            Msg::Event(Box::new(fixture::tool_event(id, kind, at))),
        );
    }
    let again = Renderer::new(theme()).plan(&state.blocks(), &[], false, 5_100.0, 80);
    assert!(
        again.commit.iter().all(|block| block.id != run),
        "a committed row is never repainted"
    );
    let blocks = state.blocks();
    let block = blocks
        .iter()
        .find(|block| block.id == run)
        .ok_or("the run is still a block")?;
    let mut expanded = Renderer::new(theme());
    expanded.set_expand_all(true);
    let detail = all_text(&expanded.render_item(transcript::Item::Block(block), 5_100.0, 80));
    assert!(
        detail.contains("edited output"),
        "an expanded call reads the source, not the committed row: {detail}"
    );
    Ok(())
}

#[test]
fn untrusted_strings_never_reach_a_cell() -> Test {
    let payload = "\u{1b}]52;c;SGVsbG8=\u{07}\u{1b}]8;;https://evil.example\u{1b}\\click\u{1b}]8;;\u{1b}\\\u{1b}[201~\u{1b}[31mred\u{1b}[0m\u{01}\u{9b}\u{07}";
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", payload, 1_000.0),
            fixture::assistant(
                "msg_a",
                1_100.0,
                2_500.0,
                vec![
                    fixture::text(&format!("before {payload} after")),
                    fixture::reasoning(payload, 1_150.0, 1_200.0),
                    fixture::tool_completed(
                        "call_1",
                        "read",
                        json!({ "path": format!("/tmp/{payload}") }),
                        payload,
                        1_200.0,
                        1_500.0,
                    ),
                    fixture::tool_completed(
                        "call_2",
                        payload,
                        json!({ "command": "true" }),
                        "ok",
                        1_500.0,
                        1_600.0,
                    ),
                ],
            ),
        ],
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let mut lines = transcript::commit_lines(&plan);
    lines.extend(transcript::tail_lines(&plan));
    assert_no_controls(&lines);
    assert!(all_text(&lines).contains("click"), "visible text survives");

    let mut expanded = Renderer::new(theme());
    expanded.set_expand_all(true);
    let plan = expanded.plan(&state.blocks(), &[], false, 5_000.0, 80);
    assert_no_controls(&transcript::commit_lines(&plan));

    let form = fixture::form("form_1", payload, payload);
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(form);
    let zone = request_zone(&requests, &["ses_1".to_string()], 80, theme());
    assert!(!zone.is_empty());
    assert_no_controls(&zone);
    Ok(())
}

#[test]
fn expand_all_opens_tool_calls_and_collapses_them_back() -> Test {
    let mut state = fixture::ready();
    let output = (1..=8)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    let call = |id: &str, command: &str, at: f64| {
        fixture::tool_completed(
            id,
            "bash",
            json!({ "command": command }),
            &output,
            at,
            at + 10.0,
        )
    };
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            4_000.0,
            vec![
                call("call_a", "make a", 1_000.0),
                call("call_b", "make b", 2_000.0),
            ],
        )],
    );
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);
    let mut renderer = Renderer::new(theme());
    let view = |renderer: &mut Renderer| -> Vec<String> {
        let total = renderer.measure(&items, 5_000.0, 80);
        renderer
            .rows(&items, 0..total)
            .iter()
            .map(line_text)
            .collect()
    };
    let collapsed = view(&mut renderer);
    assert_eq!(
        collapsed
            .iter()
            .filter(|row| row.ends_with("+5 more lines"))
            .count(),
        2,
        "{collapsed:?}"
    );

    renderer.set_expand_all(true);
    let open = view(&mut renderer);
    assert_eq!(
        open.iter().filter(|row| row.trim() == "line 8").count(),
        2,
        "{open:?}"
    );
    assert_eq!(
        open.iter().filter(|row| row.contains("more lines")).count(),
        0,
        "{open:?}"
    );

    renderer.set_expand_all(false);
    assert_eq!(
        view(&mut renderer),
        collapsed,
        "clearing expand_all collapses both calls"
    );
    Ok(())
}

#[test]
fn a_long_run_of_one_kind_compacts_into_a_count_and_a_short_one_lists_each_call() -> Test {
    let reads = |count: usize| {
        let mut state = fixture::ready();
        let content = (0..count)
            .map(|index| {
                fixture::tool_completed(
                    &format!("call_{index}"),
                    "read",
                    json!({ "path": format!("src/file_{index}.rs") }),
                    "line",
                    1_000.0,
                    3_100.0,
                )
            })
            .collect();
        fixture::load(
            &mut state,
            vec![fixture::assistant("msg_a", 1_000.0, 3_200.0, content)],
        );
        render_all(&state)
            .iter()
            .map(line_text)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
    };
    assert_eq!(reads(12), [" ● 12 reads  2.1s"]);
    let few = reads(3);
    assert_eq!(few.len(), 3, "{few:?}");
    assert!(few.iter().all(|l| l.contains("read src/file_")), "{few:?}");
    Ok(())
}

#[test]
fn running_subagents_spin_until_they_can_commit_as_finished_rows() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_spawn",
            900.0,
            950.0,
            vec![fixture::tool_completed(
                "spawn",
                "subagent",
                json!({}),
                "started",
                900.0,
                950.0,
            )],
        )],
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 1_000.0))),
    );
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_b", Some("ses_1"), 2_000.0))),
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![
                fixture::task(
                    "task_a",
                    "ses_1",
                    "ses_a",
                    "auth routes",
                    TaskStatus::Running,
                    1_000.0,
                    1_000.0,
                ),
                fixture::task(
                    "task_b",
                    "ses_1",
                    "ses_b",
                    "merge findings",
                    TaskStatus::Completed,
                    2_000.0,
                    2_100.0,
                ),
            ],
        },
    );
    let blocks = transcript::subagents(&state.tasks, state.active_session());
    assert_eq!(blocks.len(), 2);
    assert_eq!(transcript::newest_child(&state).as_deref(), Some("ses_b"));

    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &blocks, false, 5_000.0, 100);
    assert!(plan.commit.is_empty());
    let running = &plan.tail[0].lines[0].spans[1];
    assert_eq!(
        running.content,
        format!("{} ", plasma_tui::agents::spinner(5_000.0, theme()))
    );
    assert_eq!(running.style, theme().style(TextRole::Running));
    let text = all_text(&plan.tail[0].lines);
    assert!(
        text.contains("explore (a)  auth routes  running  4.0s"),
        "{text}"
    );

    let panel = plasma_tui::agents::panel(&state);
    let rows = plasma_tui::agents::panel_lines(&panel, None, None, 10, 5_000.0, 80, theme());
    let text = all_text(&rows);
    assert!(text.contains("explore  claude  auth routes"), "{text}");
    assert!(text.contains("4.0s"), "{text}");

    let next = renderer.plan(&state.blocks(), &blocks, false, 5_160.0, 100);
    assert_ne!(running.content, next.tail[0].lines[0].spans[1].content);

    let mut finished = blocks[0].task.clone();
    finished.status = TaskStatus::Completed;
    finished.time.completed = Some(5_150.0);
    let completed = [
        transcript::SubagentBlock {
            id: blocks[0].id.clone(),
            task: &finished,
            name: blocks[0].name.clone(),
        },
        blocks[1].clone(),
    ];
    let plan = renderer.plan(&state.blocks(), &completed, false, 5_200.0, 100);
    assert!(plan.tail.is_empty());
    assert_eq!(plan.commit.len(), 2);
    let mark = &plan.commit[0].lines[0].spans[1];
    assert_eq!(mark.content, format!("{} ", theme().check()));
    assert_eq!(mark.style, theme().style(TextRole::Done));
    renderer.mark_committed(&plan.commit_ids());
    assert!(
        renderer
            .plan(&state.blocks(), &completed, false, 5_300.0, 100)
            .commit
            .is_empty()
    );
    Ok(())
}

#[test]
fn a_finished_subagent_shows_its_answer_once_as_a_bounded_preview_that_expands() -> Test {
    let mut state = fixture::ready();
    let mut task = fixture::task(
        "task_a",
        "ses_1",
        "ses_a",
        "web research",
        TaskStatus::Completed,
        1_000.0,
        2_000.0,
    );
    task.time.completed = Some(2_000.0);
    let answer =
        "The date is 2026-10-25.\n\nSource one.\n\nSource two.\n\nSource three.\n\nSource four.";
    task.result = Some(answer.to_string());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![task],
        },
    );
    fixture::load_child(
        &mut state,
        "ses_a",
        vec![fixture::assistant(
            "msg_child",
            1_000.0,
            2_000.0,
            vec![
                fixture::text("I'll start by checking the date."),
                fixture::text(answer),
            ],
        )],
    );
    let notice: plasma_protocol::SessionMessage = serde_json::from_value(json!({
        "type": "synthetic",
        "id": "msg_notice",
        "time": { "created": 2_100.0 },
        "description": "web research",
        "text": format!("<subagent sessionID=\"ses_a\" taskID=\"task_a\" state=\"completed\" description=\"web research\">\n{answer}\n</subagent>"),
        "metadata": { "source": "subagent", "childID": "ses_a", "agent": "explore", "state": "completed", "taskID": "task_a" }
    }))?;
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "look it up", 900.0),
            fixture::assistant(
                "msg_spawn",
                950.0,
                980.0,
                vec![fixture::tool_completed(
                    "spawn",
                    "subagent",
                    json!({}),
                    "started",
                    950.0,
                    980.0,
                )],
            ),
            notice,
        ],
    );
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&blocks, &subagents, false, 5_000.0, 100);
    let mut lines = transcript::commit_lines(&plan);
    lines.extend(transcript::tail_lines(&plan));
    let text = all_text(&lines);
    assert!(text.contains("look it up"), "{text}");
    assert!(text.contains("The date is"), "{text}");
    assert!(!text.contains("<subagent"), "{text}");
    assert!(!text.contains("I'll start by checking"), "{text}");
    assert!(!text.contains("Source four."), "{text}");

    let wraps = renderer.wraps();
    renderer.plan(&blocks, &subagents, false, 6_000.0, 100);
    assert_eq!(
        renderer.wraps(),
        wraps,
        "a finished subagent reuses its rows"
    );

    let item = transcript::Item::Subagent(&subagents[0]);
    let preview = all_text(&renderer.render_item(item.clone(), 5_000.0, 100));
    assert!(preview.contains("The date is"), "{preview}");
    assert!(!preview.contains("click to expand"), "{preview}");
    renderer.set_expand_all(true);
    let detail = all_text(&renderer.render_item(item, 5_000.0, 100));
    assert!(detail.contains("Source four."), "{detail}");
    Ok(())
}

#[test]
fn a_streaming_fence_is_not_highlighted_and_a_table_holds() {
    let mut markdown = Markdown::new();
    let fence = "```rust\nfn main() {\n    println!(\"hi\");\n";
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let streaming = markdown.render(&block, fence, false, 60, theme(), true);
    assert!(!markdown.highlighter().loaded());
    assert!(!all_text(&streaming).contains("```"));
    let closed = markdown.render(&block, &format!("{fence}```"), true, 60, theme(), true);
    assert!(markdown.highlighter().computed() > 0);
    assert!(all_text(&closed).contains("fn main"));

    let table = "| name | state |\n| --- | --- |\n| a | running |";
    let streamed = Markdown::new().render(&block, table, false, 60, theme(), true);
    assert!(
        !all_text(&streamed).contains("running"),
        "a table holds until it closes"
    );
    let settled = Markdown::new().render(&block, table, true, 60, theme(), true);
    assert!(all_text(&settled).contains("running"));
}

#[test]
fn a_streaming_tail_matches_the_closed_render() {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    for sample in [
        "## Title\n\nA paragraph.\n\nAnother paragraph.",
        "- one\n- two\n\nAfter the list.",
        "> quoted\n\nAfter the quote.",
        "```rust\nfn main() {}\n```\n\nAfter the fence.",
    ] {
        let render = |done: bool| Markdown::new().render(&block, sample, done, 60, theme(), true);
        assert_eq!(
            all_text(&render(false)),
            all_text(&render(true)),
            "{sample:?}"
        );
    }
}

#[test]
fn sanitise_strips_control_and_keeps_layout() {
    let input = "a\u{1b}[201~b\nc\td\u{1b}]52;c;e\u{07}f";
    assert_eq!(sanitise(input), "ab\nc\tdf");
    assert_eq!(sanitise("\u{1b}[31mred\u{1b}[0m"), "red");
    assert_eq!(sanitise("a\u{e007f}\u{e0068}\u{e0074}b"), "ab");
}

#[test]
fn a_held_tool_stays_named_and_private_in_inline_and_fullscreen() {
    use plasma_tui::runtime::fullscreen_tail;
    use plasma_tui_core::config::ScreenMode;

    for (theme, interrupted) in [
        (theme(), true),
        (Theme::new(ColorTier::Mono, GlyphTier::Ascii), false),
    ] {
        let mut state = fixture::ready();
        let mut message = fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            (0..6)
                .map(|i| {
                    fixture::tool_completed(
                        &format!("read_{i}"),
                        "read",
                        json!({"path": "public.txt"}),
                        "ok",
                        1_050.0,
                        1_100.0,
                    )
                })
                .collect(),
        );
        if let plasma_protocol::SessionMessage::Assistant(assistant) = &mut message {
            assistant.time.completed = None;
            assistant.time.streamed = None;
            assistant.finish = None;
        }
        let next = fixture::assistant(
            "msg_b",
            2_100.0,
            2_300.0,
            vec![fixture::tool_completed(
                "other",
                "read",
                json!({"path": "other.txt"}),
                "ok",
                2_150.0,
                2_200.0,
            )],
        );
        fixture::load(&mut state, vec![message, next]);
        let send = |state: &mut _, kind: &str, at: f64, fields: serde_json::Value| {
            let mut data =
                json!({"sessionID": "ses_1", "assistantMessageID": "msg_a", "id": "held"});
            for (key, value) in fields.as_object().into_iter().flatten() {
                data[key] = value.clone();
            }
            update(
                state,
                Msg::Event(Box::new(fixture::event(kind, kind, at, data))),
            );
        };
        let name = format!("mcpbox {} lookup", theme.arrow());
        let mut inline = Renderer::new(theme);
        let mut fullscreen = Renderer::new(theme);
        fullscreen.set_compact(true);
        let mut draw = |state: &mut plasma_tui_core::AppState, now, check: &dyn Fn(&str)| {
            state.screen = ScreenMode::Inline;
            let plan = inline.plan(&state.blocks(), &[], false, now, 24);
            check(&all_text(&transcript::tail_lines(&plan)));
            state.screen = ScreenMode::Fullscreen;
            let view = fullscreen_tail(&mut fullscreen, state, now, 24, 40);
            assert!(view.lines.iter().all(|line| line.width() <= 24));
            check(&all_text(&view.lines));
        };
        send(
            &mut state,
            "session.tool.input.started",
            1_200.0,
            json!({"name": "mcp__mcpbox__lookup"}),
        );
        send(
            &mut state,
            "session.tool.input.ended",
            1_300.0,
            json!({"text": "private-arg"}),
        );
        draw(&mut state, 2_000.0, &|text| {
            assert!(text.contains(&name) && text.contains("0.8s"), "{text}");
            assert!(
                !text.contains("private-arg") && !text.contains("Calling"),
                "{text}"
            );
        });
        send(
            &mut state,
            "session.tool.called",
            2_000.0,
            json!({"input": {"query": "private-arg"}, "executed": true}),
        );
        for (now, elapsed) in [(3_100.0, "1.1s"), (4_700.0, "2.7s")] {
            draw(&mut state, now, &|text| {
                assert!(text.contains(&name) && text.contains(elapsed), "{text}");
                assert!(!text.contains("private-arg"), "{text}");
            });
        }
        let (event, data) = if interrupted {
            (
                "session.tool.failed",
                json!({"error": {"type": "tool", "message": "interrupted"}, "executed": true}),
            )
        } else {
            ("session.tool.success", json!({"executed": true}))
        };
        send(&mut state, event, 5_000.0, data);
        draw(&mut state, 8_000.0, &|text| {
            assert!(!text.contains("6.0s") && !text.contains("2.7s"), "{text}");
            assert!(
                !text.contains(&format!("{} {name}", theme.arrow())),
                "{text}"
            );
        });
    }
}

#[test]
fn a_tool_that_waited_for_permission_shows_only_the_time_since_the_grant() -> Test {
    let mut state = fixture::ready();
    let mut message = fixture::assistant("msg_a", 1_000.0, 2_000.0, vec![fixture::text("working")]);
    if let plasma_protocol::SessionMessage::Assistant(assistant) = &mut message {
        assistant.time.completed = None;
        assistant.time.streamed = None;
        assistant.finish = None;
    }
    fixture::load(&mut state, vec![message]);
    let input = json!({"input": {"path": "a.txt"}, "executed": true});
    for (kind, at, fields) in [
        (
            "session.tool.input.started",
            1_200.0,
            json!({"name": "write"}),
        ),
        ("session.tool.input.ended", 1_300.0, json!({"text": "{}"})),
        ("session.tool.called", 1_400.0, input.clone()),
        ("session.tool.called", 18_400.0, input),
        ("session.tool.success", 18_900.0, json!({"executed": true})),
    ] {
        let mut data = json!({"sessionID": "ses_1", "assistantMessageID": "msg_a", "id": "held"});
        for (key, value) in fields.as_object().into_iter().flatten() {
            data[key] = value.clone();
        }
        update(
            &mut state,
            Msg::Event(Box::new(fixture::event(
                &format!("{kind}@{at}"),
                kind,
                at,
                data,
            ))),
        );
    }
    let plan = Renderer::new(theme()).plan(&state.blocks(), &[], false, 19_000.0, 80);
    let text = format!(
        "{}{}",
        all_text(&transcript::commit_lines(&plan)),
        all_text(&transcript::tail_lines(&plan))
    );
    assert!(text.contains("write"), "{text}");
    assert!(text.contains("0.5s"), "{text}");
    assert!(!text.contains("18s"), "{text}");
    Ok(())
}

#[test]
fn a_finished_subagent_commits_once_without_a_following_answer() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            100.0,
            200.0,
            vec![fixture::tool_completed(
                "call_spawn",
                "subagent",
                json!({ "description": "review the patch" }),
                "started",
                120.0,
                190.0,
            )],
        )],
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![fixture::task(
                "task_a",
                "ses_1",
                "ses_a",
                "review the patch",
                TaskStatus::Completed,
                125.0,
                300.0,
            )],
        },
    );
    let blocks = state.blocks();
    let subs = transcript::subagents(&state.tasks, state.active_session());
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&blocks, &subs, false, 400.0, 80);
    assert!(plan.tail.is_empty(), "a completed sub must not stay pinned");
    let output = all_text(&transcript::commit_lines(&plan));
    assert!(output.contains("review the patch"), "{output}");
    assert!(!output.contains("sub  "), "{output}");
    assert!(output.contains("explore  review the patch"), "{output}");
    assert!(!output.contains("0.3s"), "no completion time: {output}");
    renderer.mark_committed(&plan.commit_ids());
    let next = renderer.plan(&blocks, &subs, false, 500.0, 80);
    assert!(next.commit.is_empty());
    assert!(next.tail.is_empty());
    Ok(())
}

#[test]
fn a_late_sub_completion_does_not_append_below_committed_conversation() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::assistant(
                "msg_a",
                100.0,
                300.0,
                vec![
                    fixture::tool_completed("spawn", "subagent", json!({}), "started", 10.0, 40.0),
                    fixture::text("The parent answer is already complete."),
                ],
            ),
            fixture::user("msg_next", "Next question", 350.0),
        ],
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![fixture::task(
                "task_late",
                "ses_1",
                "ses_child",
                "old background work",
                TaskStatus::Running,
                50.0,
                50.0,
            )],
        },
    );
    let mut renderer = Renderer::new(theme());
    let subs = transcript::subagents(&state.tasks, state.active_session());
    let first = renderer.plan(&state.blocks(), &subs, false, 400.0, 80);
    assert!(
        all_text(&transcript::commit_lines(&first))
            .contains("The parent answer is already complete.")
    );
    assert!(all_text(&transcript::tail_lines(&first)).contains("old background work"));
    renderer.mark_committed(&first.commit_ids());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![fixture::task(
                "task_late",
                "ses_1",
                "ses_child",
                "old background work",
                TaskStatus::Completed,
                50.0,
                500.0,
            )],
        },
    );
    let subs = transcript::subagents(&state.tasks, state.active_session());
    let blocks = state.blocks();
    let late = renderer.plan(&blocks, &subs, false, 600.0, 80);
    assert!(late.commit.is_empty());
    assert!(late.tail.is_empty());
    assert!(!all_text(&transcript::tail_lines(&late)).contains("old background work"));
    let items = transcript::sequence(&blocks, &subs);
    renderer.measure(&items, 600.0, 80);
    let history = all_text(&renderer.rows(&items, 0..100));
    assert!(history.contains("old background work"), "{history}");
    let next = renderer.plan(&blocks, &subs, false, 700.0, 80);
    assert!(next.commit.is_empty());
    assert_eq!(transcript::tail_lines(&next), transcript::tail_lines(&late));
    Ok(())
}

#[test]
fn a_late_cancelled_or_failed_sub_is_one_ordinary_row_in_retained_order() -> Test {
    for status in [
        TaskStatus::Cancelled,
        TaskStatus::Failed,
        TaskStatus::TimedOut,
    ] {
        let mut state = fixture::ready();
        fixture::load(
            &mut state,
            vec![
                fixture::assistant(
                    "msg_a",
                    100.0,
                    300.0,
                    vec![
                        fixture::tool_completed(
                            "spawn",
                            "subagent",
                            json!({}),
                            "started",
                            10.0,
                            40.0,
                        ),
                        fixture::text("The parent answer is already complete."),
                    ],
                ),
                fixture::user("msg_next", "Next question", 350.0),
            ],
        );
        let make = |status, updated| {
            fixture::task(
                "task_late",
                "ses_1",
                "ses_child",
                "old background work",
                status,
                50.0,
                updated,
            )
        };
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![make(TaskStatus::Running, 50.0)],
            },
        );
        let mut renderer = Renderer::new(theme());
        let subs = transcript::subagents(&state.tasks, state.active_session());
        let first = renderer.plan(&state.blocks(), &subs, false, 400.0, 80);
        renderer.mark_committed(&first.commit_ids());
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![make(status, 500.0)],
            },
        );
        let subs = transcript::subagents(&state.tasks, state.active_session());
        let blocks = state.blocks();
        let late = renderer.plan(&blocks, &subs, false, 600.0, 80);
        assert!(late.commit.is_empty() && late.tail.is_empty(), "{status:?}");
        let items = transcript::sequence(&blocks, &subs);
        renderer.measure(&items, 600.0, 80);
        let history = all_text(&renderer.rows(&items, 0..100));
        assert_eq!(
            history.matches("old background work").count(),
            1,
            "{history}"
        );
        let at = |needle: &'static str| history.find(needle).ok_or(needle);
        assert!(
            at("old background work")? < at("The parent answer")?,
            "{history}"
        );
        assert!(at("The parent answer")? < at("Next question")?, "{history}");
    }
    Ok(())
}

#[test]
fn a_late_resume_failure_is_reported_once_without_switching_sessions() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::assistant(
                "msg_a",
                100.0,
                300.0,
                vec![
                    fixture::tool_completed(
                        "spawn",
                        "session_resume",
                        json!({}),
                        "started",
                        10.0,
                        40.0,
                    ),
                    fixture::text("The parent answer is already complete."),
                ],
            ),
            fixture::user("msg_next", "Next question", 350.0),
        ],
    );
    let make = |status, updated| {
        let mut task = fixture::task(
            "task_late",
            "ses_1",
            "ses_child",
            "attached work",
            status,
            50.0,
            updated,
        );
        task.kind = Some("resumed".into());
        task.call_id = Some("spawn".into());
        if status == TaskStatus::Failed {
            task.error = Some("provider stopped".into());
        }
        task
    };
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![make(TaskStatus::Running, 50.0)],
        },
    );
    let mut renderer = Renderer::new(theme());
    let subs = transcript::subagents(&state.tasks, state.active_session());
    let first = renderer.plan(&state.blocks(), &subs, false, 400.0, 80);
    assert!(
        all_text(&transcript::commit_lines(&first))
            .contains("The parent answer is already complete.")
    );
    assert!(all_text(&transcript::tail_lines(&first)).contains("attached work"));
    renderer.mark_committed(&first.commit_ids());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![make(TaskStatus::Failed, 500.0)],
        },
    );
    let subs = transcript::subagents(&state.tasks, state.active_session());
    let blocks = state.blocks();
    let late = renderer.plan(&blocks, &subs, false, 600.0, 80);
    let output = all_text(&transcript::commit_lines(&late));
    assert!(
        output.contains("attached work") && output.contains("resumed"),
        "{output}"
    );
    assert!(
        output.contains("failed") && output.contains("provider stopped"),
        "{output}"
    );
    assert!(late.tail.is_empty());
    renderer.mark_committed(&late.commit_ids());
    let next = renderer.plan(&blocks, &subs, false, 700.0, 80);
    assert!(next.commit.is_empty() && next.tail.is_empty());
    assert_eq!(state.active_session(), Some("ses_1"));
    Ok(())
}

#[test]
fn resumed_old_subagents_without_retained_spawns_never_dump_at_the_bottom() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_recent",
            1_000.0,
            1_100.0,
            vec![fixture::text("Recent answer")],
        )],
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: (0..20)
                .map(|n| {
                    fixture::task(
                        &format!("task_{n}"),
                        "ses_1",
                        &format!("child_{n}"),
                        "old completed work",
                        TaskStatus::Completed,
                        10.0,
                        20.0,
                    )
                })
                .collect(),
        },
    );
    let subs = transcript::subagents(&state.tasks, state.active_session());
    assert_eq!(subs.len(), 20);
    assert_eq!(transcript::children(&state).len(), 20);
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &subs);
    assert!(
        !items
            .iter()
            .any(|item| matches!(item, transcript::Item::Subagent(_)))
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&blocks, &subs, false, 2_000.0, 80);
    assert_eq!(plan.tail.len(), 1);
    let text = all_text(&transcript::tail_lines(&plan));
    assert!(text.contains("Recent answer"));
    assert!(!text.contains("old completed work"));
    renderer.measure(&items, 2_000.0, 80);
    assert!(!all_text(&renderer.rows(&items, 0..100)).contains("old completed work"));
    Ok(())
}

#[test]
fn a_subagent_sits_after_the_tool_run_that_spawned_it() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u1", "split the work", 100.0),
            fixture::assistant(
                "msg_a1",
                110.0,
                200.0,
                vec![
                    fixture::text("Spawning a helper."),
                    fixture::tool_completed(
                        "call_spawn",
                        "subagent",
                        json!({ "description": "auth routes" }),
                        "done",
                        120.0,
                        190.0,
                    ),
                    fixture::text("first turn done"),
                ],
            ),
            fixture::user("msg_u2", "next", 300.0),
        ],
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![fixture::task(
                "task_a",
                "ses_1",
                "ses_a",
                "auth routes",
                TaskStatus::Completed,
                125.0,
                180.0,
            )],
        },
    );
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let order: Vec<String> = transcript::sequence(&blocks, &subagents)
        .iter()
        .map(|item| item.id().to_string())
        .collect();
    assert!(
        !order.iter().any(|id| id == "msg_a1:1"),
        "the subagent block stands in for its spawning run: {order:?}"
    );
    let spawn = order
        .iter()
        .position(|id| id == "msg_a1:0")
        .ok_or("expected the text before the spawn")?;
    assert_eq!(order[spawn + 1], "subagent:task_a:0", "{order:?}");
    assert!(
        order.iter().position(|id| id == "msg_u2:0") > Some(spawn + 1),
        "a later turn stays after the subagent: {order:?}"
    );
    Ok(())
}

#[test]
fn reasoning_keeps_blank_rows_between_tools_and_transcript_text() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a1",
            100.0,
            200.0,
            vec![
                fixture::tool_completed(
                    "call_1",
                    "read",
                    json!({"path": "one.rs"}),
                    "read",
                    100.0,
                    110.0,
                ),
                fixture::reasoning("**Locating agent test definitions**", 110.0, 120.0),
                fixture::text("plasma injected: 3 files changed on disk"),
                fixture::reasoning("**Continuing limited notification work**", 130.0, 140.0),
                fixture::tool_completed(
                    "call_2",
                    "read",
                    json!({"path": "two.rs"}),
                    "read",
                    140.0,
                    150.0,
                ),
                fixture::text("build complete"),
            ],
        )],
    );
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let mut renderer = Renderer::new(Theme::new(color, glyph));
            let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 100);
            let mut lines = transcript::commit_lines(&plan);
            lines.extend(transcript::tail_lines(&plan));
            let rows: Vec<String> = lines.iter().map(line_text).collect();
            for heading in [
                "Locating agent test definitions",
                "Continuing limited notification work",
            ] {
                let at = rows
                    .iter()
                    .position(|row| row.trim() == heading)
                    .ok_or("reasoning")?;
                assert!(rows[at - 1].trim().is_empty(), "{rows:#?}");
                assert!(rows[at + 1].trim().is_empty(), "{rows:#?}");
            }
            assert!(all_text(&lines).contains("plasma injected: 3 files changed on disk"));
            assert!(all_text(&lines).contains("build complete"));
        }
    }
    Ok(())
}

#[test]
fn only_the_active_sessions_requests_or_an_unwritten_page_hold_commits() -> Test {
    let mut state = fixture::ready();
    assert!(plasma_tui::runtime::holds_commits(&state, None));
    assert!(!plasma_tui::runtime::holds_commits(&state, Some("ses_1")));
    let mut child = fixture::form("frm_child", "Question", "proceed");
    child.session_id = "ses_child".to_string();
    state.requests.queue_form(child);
    assert!(
        !plasma_tui::runtime::holds_commits(&state, Some("ses_1")),
        "a request another session owns cannot be answered here and never blocks"
    );
    state
        .requests
        .queue_form(fixture::form("frm_1", "Question", "proceed"));
    assert!(plasma_tui::runtime::holds_commits(&state, Some("ses_1")));
    Ok(())
}

#[test]
fn reasoning_revealed_by_the_toggle_is_never_written_late() -> Test {
    let mut state = fixture::ready();
    state.overlays.set_reasoning_visible("ses_1", false);
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u1", "think", 100.0),
            fixture::assistant(
                "msg_a1",
                110.0,
                200.0,
                vec![
                    fixture::reasoning("old thinking", 110.0, 150.0),
                    fixture::text("answer"),
                ],
            ),
        ],
    );
    let mut renderer = Renderer::new(theme());
    let first = renderer.plan(&state.blocks(), &[], false, 5_000.0, 100);
    renderer.mark_committed(&first.commit_ids());
    update(&mut state, Msg::ToggleReasoning);
    let revealed = transcript::revealed_reasoning(&state);
    assert_eq!(revealed.len(), 1);
    renderer.mark_committed(&revealed);
    let next = renderer.plan(&state.blocks(), &[], false, 5_000.0, 100);
    assert!(
        !all_text(&transcript::commit_lines(&next)).contains("old thinking"),
        "earlier reasoning is not appended below the answer"
    );
    Ok(())
}

fn tool_with_files(
    id: &str,
    name: &str,
    input: serde_json::Value,
    files: serde_json::Value,
) -> plasma_protocol::AssistantPart {
    plasma_protocol::AssistantPart::Tool {
        id: id.to_string(),
        name: name.to_string(),
        executed: Some(true),
        state: Box::new(plasma_protocol::ToolState::Completed {
            input,
            content: vec![plasma_protocol::ToolContent::Text {
                text: "Wrote the file.".to_string(),
            }],
            metadata: Some(json!({ "files": files })),
        }),
        time: plasma_protocol::MessageTime {
            created: 1_000.0,
            completed: Some(1_400.0),
        },
    }
}

fn render_all(state: &plasma_tui_core::AppState) -> Vec<ratatui::text::Line<'static>> {
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let mut lines = transcript::commit_lines(&plan);
    lines.extend(transcript::tail_lines(&plan));
    lines
}

fn recorded_write() -> Result<plasma_protocol::AssistantPart, Box<dyn Error>> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("plasma-tui-core")
        .join("testdata")
        .join("tools")
        .join("write-completed.json");
    let recorded: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    Ok(serde_json::from_value(json!({
        "type": "tool",
        "id": "call_w",
        "name": "write",
        "executed": true,
        "state": {
            "status": "completed",
            "input": recorded["input"],
            "content": recorded["content"],
            "metadata": recorded["metadata"]
        },
        "time": { "created": 1_000.0, "completed": 1_400.0 }
    }))?)
}

#[test]
fn a_completed_write_names_its_file_and_counts_the_lines_it_changed() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![recorded_write()?],
        )],
    );
    let lines = render_all(&state);
    let text: Vec<String> = lines.iter().map(line_text).collect();
    assert!(
        text.contains(&" ● write src/new.rs:1-2 +2 −0  0.4s".to_string()),
        "{text:?}"
    );
    assert!(text.contains(&"   + fn a() {}".to_string()), "{text:?}");
    assert!(
        !text
            .iter()
            .any(|line| line.contains("Created file successfully")),
        "a write folds its output"
    );
    Ok(())
}

#[test]
fn an_edit_renders_removed_and_added_lines_with_the_changed_span_highlighted() -> Test {
    use plasma_tui::theme::TextRole;
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![tool_with_files(
                "call_e",
                "edit",
                json!({ "path": "src/retry.rs", "oldString": "3", "newString": "5" }),
                json!([{
                    "file": "src/retry.rs",
                    "status": "modified",
                    "additions": 1,
                    "deletions": 1,
                    "patch": "@@ -1,3 +1,3 @@\n fn retry() {\n-    let attempts = 3;\n+    let attempts = 5;\n }\n"
                }]),
            )],
        )],
    );
    let lines = render_all(&state);
    let removed = lines
        .iter()
        .find(|line| line_text(line) == "   -     let attempts = 3;")
        .ok_or("a removed row")?;
    let added = lines
        .iter()
        .find(|line| line_text(line) == "   +     let attempts = 5;")
        .ok_or("an added row")?;
    let styled = |line: &ratatui::text::Line<'static>, role: TextRole| {
        line.spans
            .iter()
            .filter(|span| span.style == theme().style(role))
            .map(|span| span.content.to_string())
            .collect::<String>()
    };
    assert_eq!(styled(removed, TextRole::DiffRemovedEmphasis), "3");
    assert_eq!(styled(added, TextRole::DiffAddedEmphasis), "5");
    let text: Vec<String> = lines.iter().map(line_text).collect();
    assert!(
        !text.iter().any(|line| line.contains("fn retry")),
        "the compact diff drops context"
    );
    Ok(())
}

#[test]
fn the_exit_code_line_moves_to_the_row_and_only_a_failure_shows() -> Test {
    let mut state = fixture::ready();
    let call = |id: &str, cmd: &str, out: &str, at: f64| {
        fixture::tool_completed(id, "shell", json!({ "command": cmd }), out, at, at + 10.0)
    };
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![
                call("call_ok", "git status", "M a.rs\nExit code: 0", 1_000.0),
                call("call_none", "true", "(no output)\nExit code: 0", 1_020.0),
                call(
                    "call_bad",
                    "cargo build",
                    "error: boom\nExit code: 101",
                    1_040.0,
                ),
            ],
        )],
    );
    let text: Vec<String> = render_all(&state).iter().map(line_text).collect();
    let joined = text.join("\n");
    assert!(!joined.contains("Exit code"), "{joined}");
    assert!(!joined.contains("(no output)"), "{joined}");
    let ok = text
        .iter()
        .position(|l| l == " ● shell $ git status")
        .ok_or(joined.clone())?;
    assert_eq!(text[ok + 1], "   ⎿ M a.rs");
    let bad = text
        .iter()
        .position(|l| l == " ● shell $ cargo build  exit 101")
        .ok_or(joined)?;
    assert_eq!(text[bad + 1], "   ⎿ error: boom");
    Ok(())
}

fn tool_part(id: &str, state: plasma_protocol::ToolState) -> plasma_protocol::AssistantPart {
    plasma_protocol::AssistantPart::Tool {
        id: id.to_string(),
        name: "shell".to_string(),
        executed: None,
        state: Box::new(state),
        time: plasma_protocol::MessageTime {
            created: 1_200.0,
            completed: None,
        },
    }
}

#[test]
fn the_working_line_shimmers_activity_words_without_phase_names_or_ellipses() -> Test {
    let running = |id: &str| {
        tool_part(
            id,
            plasma_protocol::ToolState::Running {
                input: json!({ "command": "cargo test --workspace" }),
                metadata: None,
            },
        )
    };
    let done = |id: &str| {
        tool_part(
            id,
            plasma_protocol::ToolState::Completed {
                input: json!({ "command": "ls" }),
                content: Vec::new(),
                metadata: None,
            },
        )
    };
    let open = |content: Vec<plasma_protocol::AssistantPart>| {
        let mut message = fixture::assistant("msg_a", 1_000.0, 2_000.0, content);
        if let plasma_protocol::SessionMessage::Assistant(assistant) = &mut message {
            assistant.time.completed = None;
            assistant.time.streamed = None;
            assistant.finish = None;
        }
        message
    };
    let mut idle = fixture::ready();
    fixture::load(&mut idle, vec![open(vec![running("t1")])]);
    assert!(plasma_tui::agents::working(&idle, 4_700.0, "ctrl+c", 100, theme()).is_none());
    for (colors, glyphs) in [
        (ColorTier::TrueColor, GlyphTier::Blocks),
        (ColorTier::Ansi256, GlyphTier::Blocks),
        (ColorTier::Ansi16, GlyphTier::Ascii),
        (ColorTier::Mono, GlyphTier::Ascii),
    ] {
        let theme = Theme::new(colors, glyphs);
        let mut state = fixture::ready();
        fixture::load(&mut state, vec![open(vec![done("t1"), running("t2")])]);
        state.sessions.set_status("ses_1", SessionStatus::Running);
        let bare = line_text(
            &plasma_tui::agents::working(&state, 4_700.0, "ctrl+c", 100, theme)
                .ok_or("a working line")?,
        );
        assert!(bare.contains("3.7s  ctrl+c interrupt"), "{bare}");
        for banned in ["thinking", "working", "writing", "cargo", "shell", "…", "·"] {
            assert!(!bare.contains(banned), "{banned} in {bare:?}");
        }

        state
            .activity
            .insert("ses_1".to_string(), "fixing the parser".to_string());
        let active = line_text(
            &plasma_tui::agents::working(&state, 4_700.0, "ctrl+c", 100, theme)
                .ok_or("a working line")?,
        );
        assert!(
            active.contains("fixing the parser  3.7s  ctrl+c interrupt"),
            "{active}"
        );

        let highlight = |now| -> Option<String> {
            plasma_tui::agents::working(&state, now, "ctrl+c", 100, theme)?
                .spans
                .into_iter()
                .find(|span| {
                    span.style
                        .add_modifier
                        .contains(ratatui::style::Modifier::BOLD)
                        && !span.content.is_empty()
                })
                .map(|span| span.content.into_owned())
        };
        assert_ne!(highlight(250.0), highlight(550.0));
    }
    Ok(())
}

#[test]
fn the_working_line_counts_down_a_provider_retry_in_every_tier() -> Test {
    for (colors, glyphs) in [
        (ColorTier::TrueColor, GlyphTier::Blocks),
        (ColorTier::Ansi256, GlyphTier::Blocks),
        (ColorTier::Ansi16, GlyphTier::Ascii),
        (ColorTier::Mono, GlyphTier::Ascii),
    ] {
        let theme = Theme::new(colors, glyphs);
        let mut state = fixture::ready();
        update(&mut state, Msg::Tick { now: 1_000.0 });
        update(
            &mut state,
            Msg::Event(Box::new(fixture::event(
                "evt_retry",
                "session.status",
                1_000.0,
                json!({
                    "sessionID": "ses_1",
                    "status": {
                        "type": "retry", "attempt": 2, "of": 8, "wait": 9_000,
                        "next": 10_000, "message": "provider returned HTTP 503"
                    }
                }),
            ))),
        );
        let row = |state: &plasma_tui_core::AppState, now: f64| -> Result<String, Box<dyn Error>> {
            let line = plasma_tui::agents::working(state, now, "ctrl+c", 100, theme)
                .ok_or("a working line")?;
            Ok(line_text(&line))
        };
        let first = row(&state, 1_000.0)?;
        assert!(
            first.contains("retrying in 9s · attempt 2 of 8: provider returned HTTP 503"),
            "{first}"
        );
        assert!(!first.contains("thinking"), "{first}");
        update(&mut state, Msg::Tick { now: 7_000.0 });
        let later = row(&state, 7_000.0)?;
        assert!(later.contains("retrying in 3s · attempt 2 of 8"), "{later}");
    }
    Ok(())
}

#[test]
fn a_reused_call_id_anchors_a_task_to_the_call_it_followed() -> Test {
    let call = |message: &str, at: f64| {
        fixture::assistant(
            message,
            at,
            at + 10.0,
            vec![fixture::tool_completed(
                "dup",
                "agent",
                json!({}),
                "started",
                at,
                at + 10.0,
            )],
        )
    };
    let loaded = |messages| {
        let mut state = fixture::ready();
        fixture::load(&mut state, messages);
        let mut task = fixture::task(
            "child",
            "ses_1",
            "ses_child",
            "explore",
            TaskStatus::Running,
            200.0,
            200.0,
        );
        task.call_id = Some("dup".into());
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![task],
            },
        );
        state
    };

    let apart = loaded(vec![
        call("msg_old", 100.0),
        fixture::user("msg_u", "again", 300.0),
        call("msg_new", 500.0),
    ]);
    let blocks = apart.blocks();
    let children = transcript::subagents(&apart.tasks, apart.active_session());
    let sequence = transcript::sequence(&blocks, &children);
    assert!(
        matches!(
            sequence.as_slice(),
            [
                transcript::Item::Subagent(_),
                transcript::Item::Block(_),
                transcript::Item::Block(_)
            ]
        ),
        "{sequence:?}"
    );

    let joined = loaded(vec![call("msg_old", 100.0), call("msg_new", 500.0)]);
    let blocks = joined.blocks();
    let children = transcript::subagents(&joined.tasks, joined.active_session());
    let sequence = transcript::sequence(&blocks, &children);
    assert!(
        matches!(
            sequence.as_slice(),
            [transcript::Item::Spawner(_, ids), transcript::Item::Subagent(_)] if ids.len() == 1
        ),
        "{sequence:?}"
    );
    Ok(())
}

#[test]
fn streaming_reasoning_renders_markdown_at_every_delta() {
    let mut renderer = Renderer::new(theme());
    let id = plasma_tui_core::BlockId::new("msg_r", 0);
    let stream = "**Locating agent test definitions**\n\nThe backoff doubles each attempt, \
                  so the third attempt waits four times the base delay.\n\nDone.";
    let mut text = String::new();
    for value in stream.chars() {
        text.push(value);
        assert_eq!(
            renderer.reasoning_lines(&id, &text, false, 24),
            Renderer::new(theme()).reasoning_lines(&id, &text, false, 24),
            "after {text:?}"
        );
    }
    let rewritten = text.replacen("backoff", "retry backoff", 1);
    assert_eq!(
        renderer.reasoning_lines(&id, &rewritten, false, 16),
        Renderer::new(theme()).reasoning_lines(&id, &rewritten, false, 16),
        "a narrower view rewraps from the start"
    );
    let finished = renderer.reasoning_lines(&id, &text, true, 80);
    assert_eq!(line_text(&finished[0]), "Locating agent test definitions");
    assert!(finished[0].spans.iter().any(|span| {
        span.style
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD)
    }));
    assert!(!all_text(&finished).contains("**"));
}

#[test]
fn prose_wraps_at_the_prose_width_and_code_keeps_its_width() {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let prose = "word ".repeat(60);
    let code = "x".repeat(160);
    let lines = Markdown::new().render(
        &block,
        &format!("{prose}\n\n- {prose}\n\n```\n{code}\n```"),
        true,
        200,
        theme(),
        true,
    );
    let text: Vec<String> = lines.iter().map(line_text).collect();
    let bar = format!("{} ", theme().vertical());
    let surface = |line: &ratatui::text::Line<'_>| {
        line.spans.iter().any(|span| span.style.bg.is_some()) || line_text(line).starts_with(&bar)
    };
    assert!(
        lines
            .iter()
            .filter(|line| !surface(line))
            .all(|line| measured(line) <= 120),
        "{text:#?}"
    );
    assert!(text.iter().any(|line| line.contains(&code)), "{text:#?}");
}

fn md(text: &str, theme: Theme) -> Vec<String> {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    Markdown::new()
        .render(&block, text, true, 60, theme, true)
        .iter()
        .map(line_text)
        .collect()
}

#[test]
fn links_are_clickable_and_always_name_their_host() -> Test {
    use plasma_tui::link;
    let on = Theme::detect(|name| match name {
        "PLASMA_COLOR" => Some("truecolor".into()),
        "PLASMA_HYPERLINKS" => Some("on".into()),
        _ => None,
    });
    let text = md(
        "See [the docs](https://example.com/a/b) or https://x.dev/y. Or <https://e.org>.",
        on,
    )
    .join("\n");
    assert!(
        text.contains(&link::mark("the docs", "https://example.com/a/b")),
        "{text:?}"
    );
    assert!(text.contains(" (example.com)"), "{text}");
    assert!(
        text.contains(&format!(
            "{}. Or",
            link::mark("https://x.dev/y", "https://x.dev/y")
        )),
        "a bare url is clickable without its full stop: {text:?}"
    );
    assert!(!text.contains("(https://e.org)"), "{text}");

    let off = md(
        "See [the docs](https://example.com/a/b) or <https://e.org>.",
        theme(),
    )
    .join("\n");
    assert!(!link::marked(&off), "{off}");
    assert!(off.contains("the docs (https://example.com/a/b)"), "{off}");

    for tier in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        let t = Theme::new(tier, GlyphTier::Blocks);
        let block = plasma_tui_core::BlockId::new("msg_link", 0);
        let lines = Markdown::new().render(
            &block,
            "See [the docs](https://example.com/a/b) or https://x.dev/y.",
            true,
            60,
            t,
            true,
        );
        let expected_fg = t.fg(TextRole::Link);
        let spans: Vec<_> = lines.iter().flat_map(|l| l.spans.iter()).collect();
        let md_link = spans
            .iter()
            .find(|s| s.content.contains("the docs"))
            .ok_or("expected markdown link span")?;
        assert_eq!(md_link.style.fg, expected_fg, "{tier:?}: {md_link:?}");
        assert!(
            md_link
                .style
                .add_modifier
                .contains(ratatui::style::Modifier::UNDERLINED),
            "{tier:?}: {md_link:?}"
        );
        let bare = spans
            .iter()
            .find(|s| s.content.contains("https://x.dev/y"))
            .ok_or("expected bare url span")?;
        assert_eq!(bare.style.fg, expected_fg, "{tier:?}: {bare:?}");
        assert!(
            bare.style
                .add_modifier
                .contains(ratatui::style::Modifier::UNDERLINED),
            "{tier:?}: {bare:?}"
        );
    }
    Ok(())
}

#[test]
fn a_failed_turn_renders_the_provider_message_in_the_transcript() -> Test {
    let mut state = fixture::ready();
    let mut message = fixture::assistant("msg_a", 1_000.0, 1_001.0, Vec::new());
    let plasma_protocol::SessionMessage::Assistant(ref mut assistant) = message else {
        return Err("the fixture is an assistant message".into());
    };
    assistant.finish = Some(plasma_protocol::FinishReason::Error);
    assistant.error = Some(plasma_protocol::StructuredError {
        kind: "provider.invalid-request".to_string(),
        message: "no healthy deployments for model=deepseek-flash".to_string(),
        status: Some(400),
    });
    fixture::load(&mut state, vec![message]);

    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 2_000.0, 80);
    let text = format!(
        "{}\n{}",
        all_text(&transcript::commit_lines(&plan)),
        all_text(&transcript::tail_lines(&plan))
    );

    assert!(
        text.contains("no healthy deployments for model=deepseek-flash"),
        "the failure explains itself instead of leaving an empty answer: {text:?}"
    );
    Ok(())
}

#[test]
fn a_subagent_without_a_spawning_call_never_hangs_under_an_unrelated_tool_run() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u1", "read the config", 90.0),
            fixture::assistant(
                "msg_a1",
                100.0,
                120.0,
                vec![fixture::tool_completed(
                    "call_read",
                    "read",
                    json!({"path": "config.toml"}),
                    "read",
                    100.0,
                    110.0,
                )],
            ),
            fixture::user("msg_u2", "next question", 200.0),
        ],
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![fixture::task(
                "task_audit",
                "ses_1",
                "ses_audit",
                "audit the config",
                TaskStatus::Completed,
                150.0,
                180.0,
            )],
        },
    );
    let blocks = state.blocks();
    let subs = transcript::subagents(&state.tasks, state.active_session());
    let order: Vec<String> = transcript::sequence(&blocks, &subs)
        .iter()
        .map(|item| item.id().to_string())
        .collect();
    assert!(
        !order.iter().any(|id| id.starts_with("subagent:")),
        "no spawning call anchors it: {order:?}"
    );
    assert!(order.iter().any(|id| id == "msg_a1:0"), "{order:?}");
    assert_eq!(transcript::children(&state).len(), 1);
    Ok(())
}

#[test]
fn a_fresh_completion_without_a_retained_spawn_shows_once_as_its_task_note() -> Test {
    let note = |created: f64| -> Result<plasma_protocol::SessionMessage, Box<dyn Error>> {
        Ok(serde_json::from_value(json!({
            "type": "synthetic", "id": "msg_note", "time": { "created": created },
            "text": "<task-notification><summary>task_audit finished</summary></task-notification>",
            "description": "task_audit finished",
            "metadata": { "source": "task", "tasks": [{ "id": "task_audit", "status": "completed" }] }
        }))?)
    };
    let history = || -> Result<Vec<plasma_protocol::SessionMessage>, Box<dyn Error>> {
        Ok(vec![
            fixture::user("msg_u", "start the audit", 100.0),
            fixture::assistant("msg_a", 110.0, 120.0, vec![fixture::text("started")]),
            note(300.0)?,
        ])
    };
    let task = || {
        fixture::task(
            "task_audit",
            "ses_1",
            "ses_audit",
            "audit the config",
            TaskStatus::Completed,
            150.0,
            290.0,
        )
    };
    let shown = |state: &plasma_tui_core::AppState| {
        let blocks = state.blocks();
        let subs = transcript::subagents(&state.tasks, state.active_session());
        let items = transcript::sequence(&blocks, &subs);
        let notes = blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::TaskNote { .. }))
            .count();
        let cards = items
            .iter()
            .filter(|item| matches!(item, transcript::Item::Subagent(_)))
            .count();
        (notes, cards)
    };
    let mut state = fixture::ready();
    fixture::load(&mut state, history()?);
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task()],
        },
    );
    assert_eq!(shown(&state), (1, 0));
    for _ in 0..2 {
        fixture::load(&mut state, history()?);
        update(
            &mut state,
            Msg::TasksLoaded {
                session_id: "ses_1".into(),
                tasks: vec![task()],
            },
        );
        assert_eq!(shown(&state), (1, 0), "a reconnect resync adds nothing");
    }
    update(&mut state, Msg::LoadOlder);
    update(
        &mut state,
        Msg::OlderMessagesLoaded {
            session_id: "ses_1".into(),
            cursor: None,
            messages: vec![fixture::user("msg_old", "earlier", 10.0)],
        },
    );
    assert_eq!(shown(&state), (1, 0), "an older page adds nothing");
    assert_eq!(transcript::children(&state).len(), 1);
    Ok(())
}

#[test]
fn ui_cards_render_after_close_and_keep_source_for_unsupported_blocks() -> Test {
    let source = r#"```ui
{"type":"key-value","title":"Build","items":[{"key":"Checks","value":3},{"key":"Clean","value":true},{"key":"Note","value":"\u001b[31m安全\u202e"}]}
{"type":"table","caption":"Plans","columns":["Plan","Contributors"],"rows":[["Free",120],["Team",40]]}"#;
    let mut state = fixture::ready();
    fixture::load(&mut state, vec![fixture::user("msg_u", "test", 1.0)]);
    let id = state
        .blocks()
        .first()
        .ok_or("missing user block")?
        .id
        .clone();
    let mut md = Markdown::new();
    let ascii = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let partial = all_text(&md.render(&id, source, false, 80, ascii, true));
    assert!(!partial.contains("Checks: 3"));
    let pending_close = format!("{source}\n```");
    let text = |lines: Vec<_>| all_text(&lines);
    assert!(!text(md.render(&id, &pending_close, false, 80, ascii, true)).contains("| Checks: 3"));
    let not_a_close = format!("{pending_close}more\n");
    assert!(!text(md.render(&id, &not_a_close, false, 80, ascii, true)).contains("| Checks: 3"));
    let terminated = format!("{pending_close}  \r\n");
    assert!(text(md.render(&id, &terminated, false, 80, ascii, true)).contains("| Checks: 3"));
    assert!(text(md.render(&id, &pending_close, true, 80, ascii, true)).contains("| Checks: 3"));
    let closed = format!("{source}\n```\n\n```example\nflowchart TD\nA --> B\n```");
    let wide = md.render(&id, &closed, true, 80, ascii, true);
    let text = all_text(&wide);
    assert!(text.contains("| Checks: 3"));
    assert!(text.contains("| Clean: true"));
    assert!(text.contains("| Note: 安全"));
    assert!(text.contains("| Free  120"));
    assert!(text.contains("A --> B"));
    assert_no_controls(&wide);
    let narrow = md.render(&id, &closed, true, 19, ascii, true);
    assert!(narrow.iter().all(|line| measured(line) <= 19));
    assert!(all_text(&narrow).contains("| Row 1"));
    assert!(all_text(&narrow).contains("120"));
    for invalid in [
        format!("{source}\n{{\"type\":\"action\"}}\n```"),
        format!("{source}\n{{not json}}\n```"),
        format!("`{source}\n```"),
        format!("{source}\n{}\n```", "x".repeat(16 * 1024 + 1)),
    ] {
        let raw = all_text(&md.render(&id, &invalid, true, 80, ascii, true));
        assert!(raw.contains("\"key-value\""));
        assert!(!raw.contains("| Checks: 3"));
    }
    Ok(())
}

#[test]
fn mermaid_uses_composer_corners_when_closed_and_wide_enough() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, vec![fixture::user("msg_u", "test", 1.0)]);
    let id = state
        .blocks()
        .first()
        .ok_or("missing user block")?
        .id
        .clone();
    let mut md = Markdown::new();
    let source = "```mermaid\nflowchart LR\nA[Read] --> B[Write]\n```";
    for tier in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::Mono, tier);
        let render = |md: &mut Markdown, closed, width| {
            all_text(&md.render(&id, source, closed, width, theme, true))
        };
        assert!(render(&mut md, false, 80).contains("flowchart LR"));
        let drawn = render(&mut md, true, 80);
        assert!(
            !drawn.contains("flowchart LR") && drawn.contains("Read") && drawn.contains("Write"),
            "{drawn}"
        );
        assert!(
            theme.corners().iter().all(|corner| drawn.contains(corner)),
            "{drawn}"
        );
        assert!(render(&mut md, true, 14).contains("flowchart LR"));
    }
    Ok(())
}

#[test]
fn wide_mermaid_sequence_diagram_compacts_with_legend_instead_of_raw_code() -> Test {
    let mut state = fixture::ready();
    fixture::load(&mut state, vec![fixture::user("msg_u", "test", 1.0)]);
    let id = state
        .blocks()
        .first()
        .ok_or("missing user block")?
        .id
        .clone();
    let mut md = Markdown::new();
    let source = concat!(
        "```mermaid\n",
        "sequenceDiagram\n",
        "    participant P as Plasma (UI)\n",
        "    participant V as Varco (HTTP proxy + ACP client)\n",
        "    participant A as agy acp (ACP agent)\n",
        "    participant G as Gemini 4 Neon\n",
        "\n",
        "    P->>V: HTTP request (model: agy/gemini-4-neon)\n",
        "    V->>A: stdin JSON-RPC: session/new + set model\n",
        "    V->>A: stdin JSON-RPC: session/prompt\n",
        "    A->>G: Antigravity backend call\n",
        "    G-->>A: Streamed thoughts & answer\n",
        "    A-->>V: stdout JSON-RPC: session/update chunks\n",
        "    V-->>P: HTTP SSE stream (reasoning + text)\n",
        "```"
    );
    for tier in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::Mono, tier);
        for width in [80u16, 120u16] {
            let lines = md.render(&id, source, true, width, theme, true);
            let drawn = all_text(&lines);
            assert!(
                !drawn.contains("sequenceDiagram"),
                "width={width} tier={tier:?}:\n{drawn}"
            );
            assert!(
                theme.corners().iter().all(|corner| drawn.contains(corner)),
                "width={width} tier={tier:?}:\n{drawn}"
            );
            for expected in [
                "Plasma (UI)",
                "Varco (HTTP proxy + ACP client)",
                "HTTP request (model: agy/gemini-4-neon)",
                "HTTP SSE stream (reasoning + text)",
            ] {
                assert!(
                    drawn.contains(expected),
                    "missing {expected:?} at width={width}:\n{drawn}"
                );
            }
            for line in &lines {
                let row: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
                assert!(
                    plasma_tui::layout::measure(&row) <= usize::from(width),
                    "overflow at width={width}: {row:?}"
                );
            }
        }
        let narrow = all_text(&md.render(&id, source, true, 20, theme, true));
        assert!(narrow.contains("sequenceDiagram"), "{narrow}");
    }
    Ok(())
}

#[test]
fn a_maximum_table_keeps_whole_rows_when_narrow() -> Test {
    let columns: Vec<_> = (1..=8).map(|n| format!("Column {n}")).collect();
    let rows: Vec<_> = (1..=40).map(|n| vec![format!("Value {n}"); 8]).collect();
    let source = format!(
        "```ui\n{}\n```",
        json!({"type":"table","caption":"Results","columns":columns,"rows":rows})
    );
    let mut state = fixture::ready();
    fixture::load(&mut state, vec![fixture::user("msg_u", "test", 1.0)]);
    let id = state.blocks().first().ok_or("missing block")?.id.clone();
    for glyphs in [GlyphTier::Ascii, GlyphTier::Blocks] {
        let theme = Theme::new(ColorTier::Mono, glyphs);
        let mut md = Markdown::new();
        let wide = all_text(&md.render(&id, &source, true, 100, theme, true));
        assert!(wide.contains("Value 40"));
        let narrow = md.render(&id, &source, true, 20, theme, true);
        assert!(narrow.len() <= 240 && narrow.iter().all(|line| measured(line) <= 20));
        let text = all_text(&narrow);
        assert!(text.contains("Column 8: Value 1"));
        assert!(text.contains("Value 26") && !text.contains("Value 27"));
        assert!(text.contains("14 rows omitted"));
    }
    Ok(())
}

#[test]
fn resumed_subagent_anchors_to_its_own_call_and_spins_purple() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::assistant(
                "msg_first",
                100.0,
                110.0,
                vec![fixture::tool_completed(
                    "resume",
                    "session_resume",
                    json!({}),
                    "started",
                    100.0,
                    110.0,
                )],
            ),
            fixture::assistant(
                "msg_later",
                200.0,
                210.0,
                vec![fixture::tool_completed(
                    "other",
                    "session_resume",
                    json!({}),
                    "preview",
                    200.0,
                    210.0,
                )],
            ),
        ],
    );
    let mut task = fixture::task(
        "attached",
        "ses_1",
        "ses_original",
        "Original title",
        TaskStatus::Running,
        300.0,
        300.0,
    );
    task.kind = Some("resumed".into());
    task.call_id = Some("resume".into());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let blocks = state.blocks();
    let children = transcript::subagents(&state.tasks, state.active_session());
    let sequence = transcript::sequence(&blocks, &children);
    assert!(
        matches!(sequence.as_slice(), [transcript::Item::Spawner(_, ids), transcript::Item::Subagent(_)] if ids == &["resume"])
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&blocks, &children, false, 5_000.0, 100);
    let mark = &plan.tail.last().ok_or("missing resumed row")?.lines[0].spans[1];
    assert_eq!(mark.style, theme().style(TextRole::ResumedRunning));

    Ok(())
}

#[test]
fn an_agent_task_anchors_to_the_call_that_spawned_it() -> Test {
    let call = |id: &str, at: f64| {
        fixture::assistant(
            &format!("msg_{id}"),
            at,
            at + 10.0,
            vec![fixture::tool_completed(
                id,
                "agent",
                json!({}),
                "started",
                at,
                at + 10.0,
            )],
        )
    };
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![call("first", 100.0), call("second", 200.0)],
    );
    let mut task = fixture::task(
        "child",
        "ses_1",
        "ses_child",
        "explore",
        TaskStatus::Running,
        300.0,
        300.0,
    );
    task.call_id = Some("first".into());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let blocks = state.blocks();
    let children = transcript::subagents(&state.tasks, state.active_session());
    let sequence = transcript::sequence(&blocks, &children);
    assert!(
        matches!(
            sequence.as_slice(),
            [transcript::Item::Spawner(_, ids), transcript::Item::Subagent(_)] if ids == &["first"]
        ),
        "{sequence:?}"
    );
    Ok(())
}

#[test]
fn a_resume_batch_shows_blocked_children_alongside_attached_children() -> Test {
    let mut state = fixture::ready();
    let output = json!([
        {"id": "ses_attached", "task": "task_attached", "status": "pending"},
        {"id": "ses_blocked", "status": "blocked", "reason": "already attached to another session"}
    ])
    .to_string();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_batch",
            100.0,
            110.0,
            vec![
                fixture::tool_completed("read", "read", json!({}), "file content", 100.0, 101.0),
                fixture::tool_completed(
                    "resume",
                    "session_resume",
                    json!({}),
                    &output,
                    101.0,
                    110.0,
                ),
            ],
        )],
    );
    let mut task = fixture::task(
        "task_attached",
        "ses_1",
        "ses_attached",
        "Existing work",
        TaskStatus::Running,
        101.0,
        111.0,
    );
    task.kind = Some("resumed".into());
    task.call_id = Some("resume".into());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let blocks = state.blocks();
    let children = transcript::subagents(&state.tasks, state.active_session());
    assert_eq!(children.len(), 1);
    for compact in [false, true] {
        let mut renderer = Renderer::new(theme());
        renderer.set_compact(compact);
        let plan = renderer.plan(&blocks, &children, false, 112.0, 100);
        let text = format!(
            "{}\n{}",
            all_text(&transcript::commit_lines(&plan)),
            all_text(&transcript::tail_lines(&plan))
        );
        assert_eq!(
            text.matches("Blocked ses_blocked: already attached to another session")
                .count(),
            1,
            "{text}"
        );
        assert!(
            text.contains("Existing work") && text.contains("resumed"),
            "{text}"
        );
        assert!(!text.contains("\"status\""), "{text}");
    }
    Ok(())
}

#[test]
fn inline_blocks_held_for_a_pending_prompt_are_not_cloned_per_frame() {
    let mut state = fixture::ready();
    state.screen = plasma_tui_core::ScreenMode::Inline;
    fixture::load(
        &mut state,
        vec![
            fixture::user("u1", "go", 900.0),
            fixture::assistant("a1", 1_000.0, 1_500.0, vec![fixture::text("done")]),
        ],
    );
    let settled = state.blocks();
    assert!(settled.iter().all(|block| block.complete));
    state.composer.set_draft("next");
    update(&mut state, Msg::SubmitPrompt);
    let held = state.blocks();
    assert!(!held.is_empty() && held.iter().all(|block| !block.complete));
    let again = state.blocks();
    assert_eq!(held.len(), again.len());
    for (a, b) in held.iter().zip(&again) {
        assert!(std::sync::Arc::ptr_eq(a, b), "a frame cloned a held block");
    }
}

#[test]
fn a_block_that_flips_between_held_and_complete_is_not_drawn_from_the_old_cache() {
    let text = "intro\n\n| left | right |\n|---|---|\n| 1111 | 2222 |";
    let block = |complete: bool| {
        std::sync::Arc::new(plasma_tui_core::Block {
            id: plasma_tui_core::BlockId::new("msg_a", 0),
            kind: BlockKind::Text {
                text: text.to_string(),
                streaming: !complete,
            },
            complete,
            version: 7,
        })
    };
    let mut renderer = Renderer::new(theme());
    let mut drawn = |complete: bool| {
        let blocks = [block(complete)];
        let items = transcript::sequence(&blocks, &[]);
        renderer.measure(&items, 5_000.0, 80);
        all_text(&renderer.rows(&items, 0..100))
    };
    assert!(!drawn(false).contains("2222"));
    assert!(drawn(true).contains("2222"));
    assert!(!drawn(false).contains("2222"));
}

#[test]
fn rejected_reason_wraps_cleanly_within_viewport_width() {
    let block = std::sync::Arc::new(plasma_tui_core::Block {
        id: plasma_tui_core::BlockId::new("msg_rej", 0),
        kind: BlockKind::Rejected {
            retry_id: "inp_1".into(),
            text: "run deploy".into(),
            reason: "This prompt was rejected because the queue is currently full and cannot accept additional submissions right now.".into(),
        },
        complete: true,
        version: 1,
    });
    let mut renderer = Renderer::new(theme());
    let lines = renderer.render_item(transcript::Item::Block(&block), 1_000.0, 40);
    assert!(
        lines.iter().all(|line| measured(line) <= 40),
        "rejected block must wrap within width 40: {:?}",
        lines.iter().map(line_text).collect::<Vec<_>>()
    );
    assert!(
        lines.len() >= 4,
        "long reason should wrap onto multiple lines"
    );
}

#[test]
fn renderer_binary_search_offsets_match_span_and_rows_across_many_items() {
    let blocks: Vec<std::sync::Arc<plasma_tui_core::Block>> = (0..60)
        .map(|i| {
            std::sync::Arc::new(plasma_tui_core::Block {
                id: plasma_tui_core::BlockId::new(format!("msg_{i}"), 0),
                kind: BlockKind::Text {
                    text: format!("Paragraph {i} with enough words to wrap cleanly when narrow."),
                    streaming: false,
                },
                complete: true,
                version: 1,
            })
        })
        .collect();
    let items = transcript::sequence(&blocks, &[]);
    let mut renderer = Renderer::new(theme());
    let total = renderer.measure(&items, 1_000.0, 40);
    let all = renderer.rows(&items, 0..total);
    assert_eq!(all.len(), total);
    for start in 0..total {
        let end = (start + 7).min(total);
        assert_eq!(
            renderer.rows(&items, start..end),
            all[start..end].to_vec(),
            "slice {start}..{end} mismatch"
        );
    }
    let last_span = renderer.span(&items, &blocks[59].id);
    assert_eq!(last_span.as_ref().map(|r| r.end), Some(total));
}

#[test]
fn compact_calls_keep_errors_and_exit_codes_readable_at_narrow_width() -> Test {
    let mut state = fixture::ready();
    let command = format!("printf {}", "x".repeat(200));
    fixture::load(
        &mut state,
        vec![
            fixture::assistant(
                "a1",
                1_000.0,
                1_500.0,
                vec![fixture::tool_completed(
                    "legacy",
                    "bash",
                    json!({"command": command}),
                    "cannot open input\nExit code: 101",
                    1_000.0,
                    1_400.0,
                )],
            ),
            fixture::user("u2", "next", 1_500.0),
            fixture::assistant(
                "a2",
                1_600.0,
                2_000.0,
                vec![fixture::tool_with_facts(
                    "timeout",
                    "shell",
                    json!({"command": command}),
                    true,
                    "no response",
                    json!({"timed_out": true}),
                )],
            ),
            fixture::user("u3", "third", 2_050.0),
            fixture::assistant(
                "a3",
                2_100.0,
                2_200.0,
                vec![fixture::tool_with_facts(
                    "mcp_error",
                    "mcp__docs__get",
                    json!({"description": command}),
                    true,
                    "document not found",
                    json!({}),
                )],
            ),
        ],
    );
    state.screen = plasma_tui_core::ScreenMode::Inline;
    let mut renderer = Renderer::new(theme());
    renderer.set_compact(true);
    let blocks: Vec<_> = state
        .blocks()
        .into_iter()
        .filter(|b| matches!(b.kind, plasma_tui_core::BlockKind::ToolRun(_)))
        .collect();
    for (block, (tag, error)) in blocks.iter().zip([
        (Some("exit 101"), "cannot open input"),
        (Some("timed out"), "no response"),
        (None, "document not found"),
    ]) {
        let collapsed = renderer.render_item(transcript::Item::Block(block), 5_000.0, 32);
        assert_eq!(collapsed.len(), 1, "compact failure summary: {collapsed:?}");
        assert!(
            line_text(&collapsed[0]).contains("1 failed"),
            "{collapsed:?}"
        );

        let mut full = Renderer::new(theme());
        full.set_compact(false);
        let rows = full.render_item(transcript::Item::Block(block), 5_000.0, 32);
        let joined = all_text(&rows);
        assert!(tag.is_none_or(|tag| joined.contains(tag)), "{rows:?}");
        assert!(joined.contains(error), "{rows:?}");
    }
    assert_eq!(blocks.len(), 3);
    Ok(())
}

#[test]
fn inline_compact_commits_each_step_once_and_keeps_user_shell_output() -> Test {
    use plasma_tui_core::{BlockId, ScreenMode};

    let mut state = fixture::ready();
    state.screen = ScreenMode::Inline;
    let tool = |id, name, output| {
        fixture::tool_completed(
            id,
            name,
            json!({"command":"printf"}),
            output,
            1_000.0,
            1_400.0,
        )
    };
    let first = fixture::assistant(
        "a1",
        1_000.0,
        1_500.0,
        vec![
            tool("c1", "shell", "model-shell-output"),
            tool("c2", "mcp__docs__get", "mcp-output"),
        ],
    );
    let second = fixture::assistant(
        "a2",
        1_600.0,
        2_000.0,
        vec![tool("shell_abc", "shell", "user-shell-output")],
    );
    fixture::load(&mut state, vec![first.clone(), second.clone()]);
    let mut renderer = Renderer::new(theme());
    renderer.set_compact(state.settings.compact_tools());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let ids = plan.commit_ids();
    assert_eq!(ids, [BlockId::new("a1", 0)]);
    let rows = all_text(&transcript::commit_lines(&plan));
    assert!(
        rows.contains("ran 1 command, called docs"),
        "inline compact summarizes model tool runs: {rows}"
    );
    assert!(
        !rows.contains("model-shell-output") && !rows.contains("mcp-output"),
        "{rows}"
    );
    assert!(all_text(&transcript::tail_lines(&plan)).contains("user-shell-output"));
    renderer.mark_committed(&ids);

    fixture::load(
        &mut state,
        vec![
            first,
            second,
            fixture::assistant(
                "a3",
                2_100.0,
                2_500.0,
                vec![tool("c3", "shell", "another result")],
            ),
        ],
    );
    let next = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    assert_eq!(next.commit_ids(), [BlockId::new("a2", 0)]);
    assert!(all_text(&transcript::commit_lines(&next)).contains("user-shell-output"));
    Ok(())
}

#[test]
fn wrapped_user_prompt_keeps_hanging_indent_and_compact_calls_stack_tightly() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user(
                "u1",
                "first line of a longer user prompt that wraps onto another line",
                900.0,
            ),
            fixture::assistant(
                "a1",
                1_000.0,
                2_000.0,
                vec![
                    fixture::tool_completed(
                        "c1",
                        "shell",
                        json!({"command": "cargo check"}),
                        "line 1\nline 2\nline 3",
                        1_000.0,
                        1_200.0,
                    ),
                    fixture::tool_completed(
                        "c2",
                        "grep",
                        json!({"pattern": "PROSE_WIDTH"}),
                        "a.rs:1\nb.rs:2\nc.rs:3",
                        1_200.0,
                        1_400.0,
                    ),
                    fixture::tool_running("c3", "shell", json!({"command": "cargo test"}), 1_500.0),
                ],
            ),
        ],
    );
    let mut renderer = Renderer::new(theme());
    renderer.set_compact(true);
    let blocks = state.blocks();

    let user_rows = renderer.render_item(transcript::Item::Block(&blocks[0]), 2_000.0, 32);
    assert!(user_rows.len() > 1, "{user_rows:?}");
    let first = line_text(&user_rows[0]);
    let second = line_text(&user_rows[1]);
    assert!(first.starts_with(" › "), "{first:?}");
    assert!(
        second.starts_with("   "),
        "continuation aligns under text: {second:?}"
    );

    let run_a = renderer.render_item(transcript::Item::Block(&blocks[1]), 2_000.0, 80);
    let run_b = renderer.render_item(transcript::Item::Block(&blocks[1]), 2_160.0, 80);
    assert_eq!(run_a.len(), 2, "{run_a:?}");
    assert!(
        line_text(&run_a[0]).contains("ran 1 command, ran 1 search"),
        "{run_a:?}"
    );
    assert!(
        run_a.iter().all(|l| !line_text(l).trim().is_empty()),
        "{run_a:?}"
    );
    assert_ne!(
        line_text(&run_a[1]),
        line_text(&run_b[1]),
        "running tool pulses"
    );
    assert!(line_text(&run_a[1]).contains(theme().spinner(2_000.0)));
    assert!(line_text(&run_b[1]).contains(theme().spinner(2_160.0)));
    Ok(())
}

#[test]
fn all_transcript_blocks_align_to_unified_rails_at_40_and_160_cols() -> Test {
    use plasma_protocol::CompactionState;
    use plasma_tui_core::{FileChange, ToolCall, ToolRunBlock, ToolStatus};

    let long_prose = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega ".repeat(3);
    let long_prose = long_prose.trim_end();

    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let t = Theme::new(color, glyphs);
            for width in [40u16, 160u16] {
                let mut renderer = Renderer::new(t);
                let render_one = |renderer: &mut Renderer, item: transcript::Item<'_>| {
                    renderer.render_item(item, 2_000.0, width)
                };
                let check_bounds =
                    |lines: &[ratatui::text::Line<'static>], max_w: usize, label: &str| {
                        for line in lines {
                            let w = measured(line);
                            assert!(
                                w <= max_w,
                                "{glyphs:?} w={width} {label}: width {w} > {max_w}: {:?}",
                                line_text(line)
                            );
                        }
                    };

                let user_block = Block {
                    id: BlockId::new("u", 0),
                    kind: BlockKind::User {
                        text: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let user_lines = render_one(&mut renderer, transcript::Item::Block(&user_block));
                assert!(user_lines.len() >= 2, "{user_lines:?}");
                check_bounds(&user_lines, usize::from(width).min(123), "User");
                let first_u = line_text(&user_lines[0]);
                assert!(
                    first_u.starts_with(&format!(" {} ", t.user_mark())),
                    "{first_u:?}"
                );
                for cont in &user_lines[1..] {
                    let s = line_text(cont);
                    assert!(s.starts_with("   ") && !s.starts_with("    "), "{s:?}");
                }

                let md_text = format!(
                    "# Top Heading\n\n## Sub Heading\n\n{long_prose}\n\n```rust\nlet x = 1;\n```\n\n| ColA | ColB |\n| --- | --- |\n| one | two |"
                );
                let text_block = Block {
                    id: BlockId::new("txt", 0),
                    kind: BlockKind::Text {
                        text: md_text,
                        streaming: false,
                    },
                    complete: true,
                    version: 1,
                };
                let text_lines = render_one(&mut renderer, transcript::Item::Block(&text_block));
                check_bounds(&text_lines, usize::from(width), "Text");
                for line in &text_lines {
                    let s = line_text(line);
                    if s.trim().is_empty() {
                        continue;
                    }
                    assert!(s.starts_with("   "), "Text at least col 3: {s:?}");
                    if s.contains("Top Heading") || s.contains("Sub Heading") || s.contains("alpha")
                    {
                        assert!(
                            !s.starts_with("    "),
                            "Text prose/heading exact col 3: {s:?}"
                        );
                        assert!(
                            measured(line) <= usize::from(width).min(123),
                            "Text prose/heading <= 123: {s:?}"
                        );
                    }
                }
                assert!(
                    text_lines
                        .iter()
                        .any(|l| line_text(l).starts_with("   Top Heading"))
                );
                assert!(
                    text_lines
                        .iter()
                        .any(|l| line_text(l).starts_with("   Sub Heading"))
                );

                let reasoning_block = Block {
                    id: BlockId::new("rsn", 0),
                    kind: BlockKind::Reasoning {
                        text: long_prose.to_string(),
                        streaming: false,
                    },
                    complete: true,
                    version: 1,
                };
                let rsn_lines =
                    render_one(&mut renderer, transcript::Item::Block(&reasoning_block));
                assert!(rsn_lines.len() >= 2);
                check_bounds(&rsn_lines, usize::from(width).min(123), "Reasoning");
                for line in &rsn_lines {
                    let s = line_text(line);
                    assert!(
                        s.starts_with("   ") && !s.starts_with("    "),
                        "Reasoning col 3: {s:?}"
                    );
                }

                let sys_block = Block {
                    id: BlockId::new("sys", 0),
                    kind: BlockKind::System {
                        text: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let sys_lines = render_one(&mut renderer, transcript::Item::Block(&sys_block));
                check_bounds(&sys_lines, usize::from(width), "System");
                for line in &sys_lines {
                    let s = line_text(line);
                    assert!(
                        s.starts_with("   ") && !s.starts_with("    "),
                        "System col 3: {s:?}"
                    );
                }

                let notice_block = Block {
                    id: BlockId::new("not", 0),
                    kind: BlockKind::Notice {
                        text: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let notice_lines =
                    render_one(&mut renderer, transcript::Item::Block(&notice_block));
                check_bounds(&notice_lines, usize::from(width), "Notice");
                for line in &notice_lines {
                    let s = line_text(line);
                    assert!(
                        s.starts_with("   ") && !s.starts_with("    "),
                        "Notice col 3: {s:?}"
                    );
                }

                let failed_block = Block {
                    id: BlockId::new("fail", 0),
                    kind: BlockKind::Failed {
                        text: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let failed_lines =
                    render_one(&mut renderer, transcript::Item::Block(&failed_block));
                assert!(failed_lines.len() >= 2, "{failed_lines:?}");
                check_bounds(&failed_lines, usize::from(width).min(123), "Failed");
                let f0 = line_text(&failed_lines[0]);
                assert!(
                    f0.starts_with(&format!(" {} ", t.cross()))
                        && !f0.starts_with(&format!(" {}  ", t.cross())),
                    "Failed line 0 col 1 glyph / col 3 text: {f0:?}"
                );
                for cont in &failed_lines[1..] {
                    let s = line_text(cont);
                    assert!(
                        s.starts_with("   ") && !s.starts_with("    "),
                        "Failed wrap col 3: {s:?}"
                    );
                }

                let rejected_block = Block {
                    id: BlockId::new("rej", 0),
                    kind: BlockKind::Rejected {
                        text: long_prose.to_string(),
                        reason: long_prose.to_string(),
                        retry_id: "r1".to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let rej_lines = render_one(&mut renderer, transcript::Item::Block(&rejected_block));
                check_bounds(&rej_lines, usize::from(width).min(123), "Rejected");
                let reason_idx = rej_lines
                    .iter()
                    .position(|l| line_text(l).starts_with(&format!(" {} ", t.cross())))
                    .ok_or("Rejected cross line")?;
                for cont in &rej_lines[reason_idx + 1..] {
                    let s = line_text(cont);
                    assert!(
                        s.starts_with("   ") && !s.starts_with("    "),
                        "Rejected wrap col 3: {s:?}"
                    );
                }

                let comp_block = Block {
                    id: BlockId::new("cmp", 0),
                    kind: BlockKind::Compaction {
                        status: CompactionState::Completed,
                        summary: Some(long_prose.to_string()),
                    },
                    complete: true,
                    version: 1,
                };
                let cmp_lines = render_one(&mut renderer, transcript::Item::Block(&comp_block));
                assert!(cmp_lines.len() >= 2);
                check_bounds(&cmp_lines, usize::from(width).min(123), "Compaction");
                let cmp0 = line_text(&cmp_lines[0]);
                assert!(
                    cmp0.starts_with(&format!(" {} compaction done", t.bullet())),
                    "{cmp0:?}"
                );
                for cont in &cmp_lines[1..] {
                    let s = line_text(cont);
                    assert!(
                        s.starts_with("   ") && !s.starts_with("    "),
                        "Compaction summary col 3: {s:?}"
                    );
                }

                let mcp_block = Block {
                    id: BlockId::new("mcp", 0),
                    kind: BlockKind::McpFailed {
                        server: "files".to_string(),
                        reason: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let mcp_lines = render_one(&mut renderer, transcript::Item::Block(&mcp_block));
                if width == 40 {
                    assert!(mcp_lines.len() >= 2, "{mcp_lines:?}");
                }
                check_bounds(&mcp_lines, usize::from(width), "McpFailed");
                let m0 = line_text(&mcp_lines[0]);
                assert!(m0.starts_with(&format!(" {} mcp ", t.bullet())), "{m0:?}");
                for cont in &mcp_lines[1..] {
                    let s = line_text(cont);
                    assert!(
                        s.starts_with("   ") && !s.starts_with("    "),
                        "McpFailed wrap col 3: {s:?}"
                    );
                }

                let other_block = Block {
                    id: BlockId::new("oth", 0),
                    kind: BlockKind::Other {
                        kind: "custom-event-with-a-very-long-identifier-exceeding-forty-cols"
                            .to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let other_lines = render_one(&mut renderer, transcript::Item::Block(&other_block));
                check_bounds(&other_lines, usize::from(width), "Other");
                let oth0 = line_text(&other_lines[0]);
                assert!(oth0.starts_with("   custom"), "Other col 3: {oth0:?}");

                let task_note = Block {
                    id: BlockId::new("tn", 0),
                    kind: BlockKind::TaskNote {
                        text: "background job".to_string(),
                        status: TaskStatus::Completed,
                        body: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let inj = Block {
                    id: BlockId::new("inj", 0),
                    kind: BlockKind::Injection {
                        text: "file changed".to_string(),
                        body: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let skill = Block {
                    id: BlockId::new("skl", 0),
                    kind: BlockKind::Skill {
                        name: "rust".to_string(),
                        body: long_prose.to_string(),
                    },
                    complete: true,
                    version: 1,
                };
                let tn_collapsed = render_one(&mut renderer, transcript::Item::Block(&task_note));
                check_bounds(&tn_collapsed, usize::from(width), "TaskNote collapsed");
                assert!(line_text(&tn_collapsed[0]).starts_with(&format!(" {} ", t.check())));

                let mut expanded_renderer = Renderer::new(t);
                expanded_renderer.set_expand_all(true);
                let tn_open = expanded_renderer.render_item(
                    transcript::Item::Block(&task_note),
                    2_000.0,
                    width,
                );
                check_bounds(&tn_open, usize::from(width), "TaskNote expanded");
                for cont in &tn_open[1..] {
                    assert!(
                        line_text(cont).starts_with("   "),
                        "TaskNote body col 3: {:?}",
                        line_text(cont)
                    );
                }
                for (name, blk) in [("Injection", &inj), ("Skill", &skill)] {
                    let rows =
                        expanded_renderer.render_item(transcript::Item::Block(blk), 2_000.0, width);
                    check_bounds(&rows, usize::from(width), name);
                    assert!(
                        line_text(&rows[0]).starts_with(&format!(" {} {}", t.vertical(), t.flow())),
                        "{name} header rail: {:?}",
                        line_text(&rows[0])
                    );
                    for body_row in &rows[1..] {
                        assert!(
                            line_text(body_row).starts_with(&format!(" {}   ", t.vertical())),
                            "{name} body rail: {:?}",
                            line_text(body_row)
                        );
                    }
                }

                let single_stack = Block {
                    id: BlockId::new("tr_stack", 0),
                    kind: BlockKind::ToolRun(ToolRunBlock {
                        calls: vec![
                            ToolCall {
                                id: "c1".into(),
                                name: "read".into(),
                                part_index: 0,
                                status: ToolStatus::Completed,
                                executed: true,
                                queued: false,
                                queue_reason: None,
                                started: Some(1_000.0),
                                completed: Some(1_050.0),
                                detail: Some("src/a.rs".into()),
                                files: Vec::new(),
                                output: Some("fn a() {}".into()),
                                error: None,
                                facts: Default::default(),
                            },
                            ToolCall {
                                id: "c2".into(),
                                name: "grep".into(),
                                part_index: 1,
                                status: ToolStatus::Completed,
                                executed: true,
                                queued: false,
                                queue_reason: None,
                                started: Some(1_050.0),
                                completed: Some(1_080.0),
                                detail: Some("PROSE_WIDTH".into()),
                                files: Vec::new(),
                                output: Some("src/markdown.rs:1".into()),
                                error: None,
                                facts: Default::default(),
                            },
                            ToolCall {
                                id: "c3".into(),
                                name: "bash".into(),
                                part_index: 2,
                                status: ToolStatus::Completed,
                                executed: true,
                                queued: false,
                                queue_reason: None,
                                started: Some(1_080.0),
                                completed: Some(1_090.0),
                                detail: Some("pwd".into()),
                                files: Vec::new(),
                                output: Some("ok".into()),
                                error: None,
                                facts: Default::default(),
                            },
                        ],
                        live: false,
                        complete: true,
                        started: Some(1_000.0),
                        completed: Some(1_090.0),
                    }),
                    complete: true,
                    version: 1,
                };
                let mut compact_r = Renderer::new(t);
                compact_r.set_compact(true);
                let compact_lines =
                    compact_r.render_item(transcript::Item::Block(&single_stack), 2_000.0, width);
                assert_eq!(
                    compact_lines.len(),
                    1,
                    "compact mode collapses to one summary row: {compact_lines:?}"
                );
                check_bounds(&compact_lines, usize::from(width), "ToolRun compact");
                assert!(
                    line_text(&compact_lines[0]).starts_with(&format!(" {} ", t.check())),
                    "ToolRun col 1/3: {:?}",
                    line_text(&compact_lines[0])
                );

                let mut grouped_r = Renderer::new(t);
                grouped_r.set_compact(true);
                grouped_r.set_expand_all(true);
                let grouped_open =
                    grouped_r.render_item(transcript::Item::Block(&single_stack), 2_000.0, width);
                assert_eq!(
                    grouped_open.len(),
                    9,
                    "summary + 3 expanded calls: {grouped_open:?}"
                );
                check_bounds(&grouped_open, usize::from(width), "ToolRun grouped open");
                assert!(line_text(&grouped_open[0]).starts_with(&format!(" {} ", t.check())));
                for call_name in ["read", "grep", "shell"] {
                    let nested = grouped_open[1..]
                        .iter()
                        .map(line_text)
                        .find(|line| line.contains(call_name))
                        .ok_or_else(|| format!("missing expanded {call_name}: {grouped_open:?}"))?;
                    assert!(
                        nested.starts_with(&format!("   {} ", t.check())),
                        "nested call col 3/5: {nested:?}"
                    );
                }

                let all_running = Block {
                    id: BlockId::new("tr_run", 0),
                    kind: BlockKind::ToolRun(ToolRunBlock {
                        calls: vec![
                            ToolCall {
                                id: "r1".into(),
                                name: "bash".into(),
                                part_index: 0,
                                status: ToolStatus::Running,
                                executed: true,
                                queued: false,
                                queue_reason: None,
                                started: Some(1_000.0),
                                completed: None,
                                detail: Some("cargo check".into()),
                                files: Vec::new(),
                                output: None,
                                error: None,
                                facts: Default::default(),
                            },
                            ToolCall {
                                id: "r2".into(),
                                name: "read".into(),
                                part_index: 1,
                                status: ToolStatus::Streaming,
                                executed: true,
                                queued: false,
                                queue_reason: None,
                                started: Some(1_100.0),
                                completed: None,
                                detail: Some("src/lib.rs".into()),
                                files: Vec::new(),
                                output: None,
                                error: None,
                                facts: Default::default(),
                            },
                        ],
                        live: true,
                        complete: false,
                        started: Some(1_000.0),
                        completed: None,
                    }),
                    complete: false,
                    version: 1,
                };
                let run_only =
                    grouped_r.render_item(transcript::Item::Block(&all_running), 2_000.0, width);
                assert_eq!(run_only.len(), 2, "{run_only:?}");
                check_bounds(&run_only, usize::from(width), "ToolRun done.is_empty()");
                for line in &run_only {
                    let s = line_text(line);
                    assert!(
                        s.starts_with(&format!(" {} ", t.spinner(2_000.0))),
                        "done.is_empty() running call must stay at col 1/3: {s:?}"
                    );
                }

                let diff_and_out = Block {
                    id: BlockId::new("tr_diff", 0),
                    kind: BlockKind::ToolRun(ToolRunBlock {
                        calls: vec![
                            ToolCall {
                                id: "d1".into(),
                                name: "edit".into(),
                                part_index: 0,
                                status: ToolStatus::Completed,
                                executed: true,
                                queued: false,
                                queue_reason: None,
                                started: Some(1_000.0),
                                completed: Some(1_200.0),
                                detail: Some("src/lib.rs".into()),
                                files: vec![FileChange {
                                    file: "src/lib.rs".into(),
                                    status: Some("modified".into()),
                                    additions: 1,
                                    deletions: 1,
                                    patch: Some(
                                        "@@ -1,2 +1,2 @@\n-old_call();\n+new_call();\n".into(),
                                    ),
                                    omitted: None,
                                }],
                                output: None,
                                error: None,
                                facts: Default::default(),
                            },
                            ToolCall {
                                id: "o1".into(),
                                name: "bash".into(),
                                part_index: 1,
                                status: ToolStatus::Completed,
                                executed: true,
                                queued: false,
                                queue_reason: None,
                                started: Some(1_200.0),
                                completed: Some(1_400.0),
                                detail: Some("echo hi".into()),
                                files: Vec::new(),
                                output: Some("row 1\nrow 2".into()),
                                error: None,
                                facts: Default::default(),
                            },
                        ],
                        live: false,
                        complete: true,
                        started: Some(1_000.0),
                        completed: Some(1_400.0),
                    }),
                    complete: true,
                    version: 1,
                };
                let mut non_compact = Renderer::new(t);
                non_compact.set_compact(false);
                let diff_lines =
                    non_compact.render_item(transcript::Item::Block(&diff_and_out), 2_000.0, width);
                check_bounds(&diff_lines, usize::from(width), "ToolRun diff+out");
                assert!(
                    diff_lines
                        .iter()
                        .any(|l| line_text(l).starts_with("   - old_call"))
                );
                assert!(
                    diff_lines
                        .iter()
                        .any(|l| line_text(l).starts_with("   + new_call"))
                );
                assert!(
                    diff_lines
                        .iter()
                        .any(|l| line_text(l).starts_with(&format!("   {} row 1", t.elbow())))
                );
                assert!(
                    diff_lines
                        .iter()
                        .any(|l| line_text(l).starts_with("     row 2"))
                );

                let mut sub_task = fixture::task(
                    "sub_1",
                    "ses_1",
                    "ses_sub",
                    "check rails",
                    TaskStatus::Completed,
                    1_000.0,
                    2_000.0,
                );
                sub_task.result =
                    Some("line one\n\nline two\n\nline three\n\nline four\n\nline five".into());
                let sub = transcript::SubagentBlock {
                    id: BlockId::new("sub_1", 0),
                    name: "explore".into(),
                    task: &sub_task,
                };
                let sub_lines = render_one(&mut renderer, transcript::Item::Subagent(&sub));
                check_bounds(&sub_lines, usize::from(width), "Subagent");
                assert!(line_text(&sub_lines[0]).starts_with(&format!(" {} explore", t.check())));
                assert!(
                    line_text(&sub_lines[1]).starts_with(&format!("   {} line one", t.elbow()))
                );
                assert!(line_text(&sub_lines[2]).starts_with("     line two"));
                assert!(line_text(&sub_lines[3]).starts_with("     line three"));
                let omitted_row = line_text(&sub_lines[4]);
                assert!(
                    omitted_row.starts_with("     +2 more lines"),
                    "Subagent omitted hint must align to col 5: {omitted_row:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn narrow_overflow_mixed_tool_stack_and_tab_sanitisation() -> Test {
    use plasma_protocol::CompactionState;
    use plasma_tui_core::{FileChange, ToolCall, ToolRunBlock, ToolStatus};

    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let t = Theme::new(color, glyphs);

            let mixed = Block {
                id: BlockId::new("tr_mixed", 0),
                kind: BlockKind::ToolRun(ToolRunBlock {
                    calls: vec![
                        ToolCall {
                            id: "m1".into(),
                            name: "read".into(),
                            part_index: 0,
                            status: ToolStatus::Completed,
                            executed: true,
                            queued: false,
                            queue_reason: None,
                            started: Some(1_000.0),
                            completed: Some(1_050.0),
                            detail: Some("src/a.rs".into()),
                            files: Vec::new(),
                            output: None,
                            error: None,
                            facts: Default::default(),
                        },
                        ToolCall {
                            id: "m2".into(),
                            name: "edit".into(),
                            part_index: 1,
                            status: ToolStatus::Completed,
                            executed: true,
                            queued: false,
                            queue_reason: None,
                            started: Some(1_050.0),
                            completed: Some(1_100.0),
                            detail: Some("src/b.rs".into()),
                            files: vec![FileChange {
                                file: "src/b.rs".into(),
                                status: Some("modified".into()),
                                additions: 1,
                                deletions: 1,
                                patch: Some("@@ -1,1 +1,1 @@\n-old\n+new\n".into()),
                                omitted: None,
                            }],
                            output: None,
                            error: None,
                            facts: Default::default(),
                        },
                        ToolCall {
                            id: "m3".into(),
                            name: "grep".into(),
                            part_index: 2,
                            status: ToolStatus::Completed,
                            executed: true,
                            queued: false,
                            queue_reason: None,
                            started: Some(1_100.0),
                            completed: Some(1_120.0),
                            detail: Some("foo".into()),
                            files: Vec::new(),
                            output: None,
                            error: None,
                            facts: Default::default(),
                        },
                        ToolCall {
                            id: "m4".into(),
                            name: "bash".into(),
                            part_index: 3,
                            status: ToolStatus::Completed,
                            executed: true,
                            queued: false,
                            queue_reason: None,
                            started: Some(1_120.0),
                            completed: Some(1_140.0),
                            detail: Some("true".into()),
                            files: Vec::new(),
                            output: None,
                            error: None,
                            facts: Default::default(),
                        },
                    ],
                    live: false,
                    complete: true,
                    started: Some(1_000.0),
                    completed: Some(1_140.0),
                }),
                complete: true,
                version: 1,
            };
            let mut compact_r = Renderer::new(t);
            compact_r.set_compact(true);
            let compact_lines = compact_r.render_item(transcript::Item::Block(&mixed), 2_000.0, 80);
            assert_eq!(
                compact_lines.len(),
                1,
                "compact collapses mixed run to one summary line with diff totals: {compact_lines:?}"
            );
            let summary_text = line_text(&compact_lines[0]);
            assert!(
                summary_text.contains("read 1 file, edited 1 file, ran 1 search, ran 1 command +1"),
                "{summary_text:?}"
            );

            let mut full_r = Renderer::new(t);
            full_r.set_compact(false);
            let mixed_lines = full_r.render_item(transcript::Item::Block(&mixed), 2_000.0, 80);
            let mixed_rows: Vec<String> = mixed_lines.iter().map(line_text).collect();
            assert_eq!(mixed_rows.len(), 8, "mixed stack rows: {mixed_rows:?}");
            assert!(mixed_rows[1].is_empty(), "{mixed_rows:?}");
            assert!(mixed_rows[5].is_empty(), "{mixed_rows:?}");
            assert!(
                !mixed_rows[0].is_empty() && !mixed_rows[6].is_empty() && !mixed_rows[7].is_empty()
            );

            let sub_none_task = fixture::task(
                "sub_none",
                "ses_1",
                "ses_sub_none",
                "check\treturned",
                TaskStatus::Completed,
                1_000.0,
                2_000.0,
            );
            let sub_none = transcript::SubagentBlock {
                id: BlockId::new("sub_none", 0),
                name: "explore\tagent".into(),
                task: &sub_none_task,
            };
            let mut r = Renderer::new(t);
            for width in [10u16, 20u16] {
                let lines = r.render_item(transcript::Item::Subagent(&sub_none), 2_000.0, width);
                assert_no_controls(&lines);
                for line in &lines {
                    assert!(
                        measured(line) <= usize::from(width),
                        "{color:?} {glyphs:?} w={width} subagent None overflow: {:?}",
                        line_text(line)
                    );
                }
            }

            let long_body = (0..205)
                .map(|i| format!("row\t{i}"))
                .collect::<Vec<_>>()
                .join("\n");
            let blocks_205 = [
                Block {
                    id: BlockId::new("tn205", 0),
                    kind: BlockKind::TaskNote {
                        text: "bg\ttask".into(),
                        status: TaskStatus::Completed,
                        body: long_body.clone(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("inj205", 0),
                    kind: BlockKind::Injection {
                        text: "inj\tfile".into(),
                        body: long_body.clone(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("skl205", 0),
                    kind: BlockKind::Skill {
                        name: "skill\tname".into(),
                        body: long_body,
                    },
                    complete: true,
                    version: 1,
                },
            ];
            let mut exp_r = Renderer::new(t);
            exp_r.set_expand_all(true);
            for blk in &blocks_205 {
                let lines = exp_r.render_item(transcript::Item::Block(blk), 2_000.0, 10);
                assert_no_controls(&lines);
                for line in &lines {
                    assert!(
                        measured(line) <= 10,
                        "{color:?} {glyphs:?} expanded >200 overflow at w=10: {:?}",
                        line_text(line)
                    );
                }
            }

            let tabbed_blocks = vec![
                Block {
                    id: BlockId::new("tb_txt", 0),
                    kind: BlockKind::Text {
                        text: "# H1\tTab\n\nBody\tprose `code\tbit`".into(),
                        streaming: false,
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_rsn", 0),
                    kind: BlockKind::Reasoning {
                        text: "think\tdeep".into(),
                        streaming: false,
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_sys", 0),
                    kind: BlockKind::System {
                        text: "sys\tmsg".into(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_not", 0),
                    kind: BlockKind::Notice {
                        text: "note\tline".into(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_fail", 0),
                    kind: BlockKind::Failed {
                        text: "err\tmsg".into(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_rej", 0),
                    kind: BlockKind::Rejected {
                        text: "cmd\targ".into(),
                        reason: "nope\treason".into(),
                        retry_id: "r1".into(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_cmp", 0),
                    kind: BlockKind::Compaction {
                        status: CompactionState::Completed,
                        summary: Some("sum\tmary".into()),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_mcp", 0),
                    kind: BlockKind::McpFailed {
                        server: "srv\t1".into(),
                        reason: "bad\tstart".into(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_oth", 0),
                    kind: BlockKind::Other {
                        kind: "other\tkind".into(),
                    },
                    complete: true,
                    version: 1,
                },
                Block {
                    id: BlockId::new("tb_run", 0),
                    kind: BlockKind::ToolRun(ToolRunBlock {
                        calls: vec![ToolCall {
                            id: "t1".into(),
                            name: "mcp__srv\t1__tool\t2".into(),
                            part_index: 0,
                            status: ToolStatus::Error,
                            executed: true,
                            queued: false,
                            queue_reason: None,
                            started: Some(1_000.0),
                            completed: Some(1_200.0),
                            detail: Some("arg\tval".into()),
                            files: vec![FileChange {
                                file: "src/file\tname.rs".into(),
                                status: Some("modified".into()),
                                additions: 1,
                                deletions: 1,
                                patch: Some("@@ -1,1 +1,1 @@ fn\thdr\n-a\tb\n+c\td\n".into()),
                                omitted: None,
                            }],
                            output: Some("out\tput\nExit code: 1\t2".into()),
                            error: Some("boom\terr".into()),
                            facts: Default::default(),
                        }],
                        live: false,
                        complete: true,
                        started: Some(1_000.0),
                        completed: Some(1_200.0),
                    }),
                    complete: true,
                    version: 1,
                },
            ];
            for width in [10u16, 40u16] {
                for blk in &tabbed_blocks {
                    let lines = exp_r.render_item(transcript::Item::Block(blk), 2_000.0, width);
                    assert_no_controls(&lines);
                    for line in &lines {
                        assert!(
                            measured(line) <= usize::from(width),
                            "{color:?} {glyphs:?} w={width} tabbed overflow: {:?}",
                            line_text(line)
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn compact_mode_collapses_all_settled_non_diff_model_tools_to_one_row() -> Test {
    let tools = [
        ("shell", json!({"command": "cargo check --all-targets"})),
        ("bash", json!({"command": "git status --short"})),
        ("mcp__docs__get", json!({"id": "guide"})),
        ("mcp__tracker__issue_get", json!({"id": "42"})),
        ("grep", json!({"pattern": "render_call_rows"})),
        ("glob", json!({"pattern": "crates/**/*.rs"})),
        ("list", json!({"path": "crates/plasma-tui"})),
        (
            "read",
            json!({"path": "crates/plasma-tui/src/transcript.rs"}),
        ),
        ("web_search", json!({"query": "ratatui buffer lines"})),
        ("web_fetch", json!({"url": "https://example.com/docs"})),
        ("fetch", json!({"url": "https://example.com/spec"})),
    ];

    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let t = Theme::new(ColorTier::TrueColor, glyphs);
        for (name, input) in &tools {
            let part = fixture::tool_completed(
                "call_1",
                name,
                input.clone(),
                "first line of output\nsecond line of output\nthird line of output",
                1_000.0,
                1_050.0,
            );
            let mut state = fixture::ready();
            fixture::load(
                &mut state,
                vec![fixture::assistant("a1", 1_000.0, 1_100.0, vec![part])],
            );
            let blocks = state.blocks();
            let items = transcript::sequence(&blocks, &[]);

            let mut renderer = Renderer::new(t);
            renderer.set_compact(true);

            let total = renderer.measure(&items, 2_000.0, 60);
            assert_eq!(total, 1, "{name} {glyphs:?}");
            let rows = renderer.rows(&items, 0..total);
            let row = line_text(&rows[0]);
            assert!(measured(&rows[0]) <= 60, "{name}: {row:?}");
            assert!(
                !row.contains("first line of output") && !row.contains("Compact tool calls"),
                "{name} leaked body/card in compact mode: {row:?}"
            );

            renderer.set_expand_all(true);
            assert!(
                renderer.measure(&items, 2_000.0, 60) > 1,
                "{name} failed to expand under expand_all"
            );
            renderer.set_expand_all(false);
            assert_eq!(renderer.measure(&items, 2_000.0, 60), 1);
        }
    }
    Ok(())
}

#[test]
fn runtime_toggle_expand_all_keeps_scroll_anchor_valid() -> Test {
    use plasma_tui::runtime::{fullscreen_tail, toggle_expand_all};
    use plasma_tui_core::ScreenMode;

    let mut state = fixture::ready();
    state.screen = ScreenMode::Fullscreen;
    fixture::load(
        &mut state,
        vec![
            fixture::user("u1", "inspect files", 900.0),
            fixture::assistant(
                "a1",
                1_000.0,
                1_200.0,
                vec![
                    fixture::tool_completed(
                        "c1",
                        "read",
                        json!({"path": "a.rs"}),
                        "line a1\nline a2",
                        1_000.0,
                        1_050.0,
                    ),
                    fixture::tool_completed(
                        "c2",
                        "shell",
                        json!({"command": "echo ok"}),
                        "ok\ndone",
                        1_060.0,
                        1_100.0,
                    ),
                ],
            ),
            fixture::assistant(
                "a2",
                1_300.0,
                1_400.0,
                vec![fixture::tool_completed(
                    "c3",
                    "grep",
                    json!({"pattern": "fn main"}),
                    "src/main.rs:1",
                    1_300.0,
                    1_350.0,
                )],
            ),
        ],
    );

    let t = theme();
    let mut renderer = Renderer::new(t);
    renderer.set_compact(true);

    let collapsed = fullscreen_tail(&mut renderer, &mut state, 2_000.0, 80, 24);
    assert!(state.scroll.following());

    toggle_expand_all(&mut renderer, &mut state, 2_000.0, 80, 24);
    assert!(renderer.expand_all());
    let expanded_all = fullscreen_tail(&mut renderer, &mut state, 2_000.0, 80, 24);
    assert!(expanded_all.rows > collapsed.rows);
    assert!(state.scroll.following());
    assert!(
        expanded_all
            .lines
            .iter()
            .any(|l| line_text(l).contains("src/main.rs:1")),
        "{:?}",
        expanded_all.lines.iter().map(line_text).collect::<Vec<_>>()
    );

    toggle_expand_all(&mut renderer, &mut state, 2_000.0, 80, 24);
    assert!(!renderer.expand_all());
    let collapsed_again = fullscreen_tail(&mut renderer, &mut state, 2_000.0, 80, 24);
    assert_eq!(collapsed_again.rows, collapsed.rows);
    Ok(())
}

#[test]
fn full_mode_renders_multiline_shell_commands_without_dark_bg_or_cramped_cut() -> Test {
    let cmd = "git status --short &&\ncargo test -p plasma-tui -- --nocapture &&\necho all-four-lines-visible &&\necho fourth-line-tail";
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "a1",
            1_000.0,
            1_400.0,
            vec![fixture::tool_completed(
                "sh1",
                "shell",
                json!({"command": cmd}),
                "ok\n",
                1_000.0,
                1_300.0,
            )],
        )],
    );
    let blocks = state.blocks();

    for tier in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let t = Theme::new(tier, glyphs);
            let mut renderer = Renderer::new(t);
            renderer.set_compact(false);
            let plan = renderer.plan(&blocks, &[], false, 2_000.0, 80);
            let mut lines = transcript::commit_lines(&plan);
            lines.extend(transcript::tail_lines(&plan));
            let rendered = all_text(&lines);
            assert!(
                rendered.contains("$ git status --short &&"),
                "{tier:?} {glyphs:?}: {rendered}"
            );
            assert!(
                rendered.contains("cargo test -p plasma-tui"),
                "{tier:?} {glyphs:?}: {rendered}"
            );
            assert!(
                rendered.contains("echo all-four-lines-visible"),
                "{tier:?} {glyphs:?}: {rendered}"
            );
            assert!(
                rendered.contains("echo fourth-line-tail"),
                "{tier:?} {glyphs:?}: {rendered}"
            );
            assert!(
                lines
                    .iter()
                    .flat_map(|l| &l.spans)
                    .all(|s| s.style.bg.is_none()),
                "{tier:?} {glyphs:?}: shell commands must not paint forced dark bg boxes"
            );
            if glyphs == GlyphTier::Ascii {
                assert!(rendered.is_ascii(), "{tier:?}: {rendered:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn measure_skips_offscreen_highlighting_and_prunes_frozen_markdown() -> Test {
    use plasma_tui::runtime::fullscreen_tail;
    use plasma_tui_core::ScreenMode;

    let mut state = fixture::ready();
    state.screen = ScreenMode::Fullscreen;
    let messages: Vec<_> = (0..30)
        .map(|i| {
            fixture::assistant(
                &format!("a_{i}"),
                1_000.0 + f64::from(i) * 10.0,
                1_005.0 + f64::from(i) * 10.0,
                vec![fixture::text(&format!(
                    "Block {i}\n\n```rust\nfn f_{i}() -> usize {{ {i} }}\n```"
                ))],
            )
        })
        .collect();
    fixture::load(&mut state, messages);
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);

    let t = theme();
    let mut renderer = Renderer::new(t);
    let _total = renderer.measure(&items, 2_000.0, 80);
    assert_eq!(
        renderer.highlighter().computed(),
        0,
        "measure() must skip syntax highlighting for off-screen code fences"
    );

    let _tail = fullscreen_tail(&mut renderer, &mut state, 2_000.0, 80, 12);
    let highlighted = renderer.highlighter().computed();
    assert!(
        highlighted > 0 && highlighted < 10,
        "expected only visible tail blocks highlighted, got {highlighted}"
    );

    let mut streaming = Renderer::new(t);
    let stream_block = std::sync::Arc::new(plasma_tui_core::Block {
        id: plasma_tui_core::BlockId::new("stream_1", 0),
        kind: BlockKind::Text {
            text: "First paragraph.\n\nSecond paragraph still streaming".into(),
            streaming: true,
        },
        complete: false,
        version: 1,
    });
    let stream_blocks = [stream_block];
    let stream_items = transcript::sequence(&stream_blocks, &[]);
    streaming.measure(&stream_items, 2_000.0, 80);
    assert_eq!(streaming.frozen_markdown_blocks(), 1);
    streaming.measure(&[], 2_000.0, 80);
    assert_eq!(
        streaming.frozen_markdown_blocks(),
        0,
        "pruning renderer cache must also prune Markdown::frozen"
    );
    Ok(())
}

#[test]
fn shell_rows_always_show_command_or_wait_across_streaming_running_wait_and_user_shell() -> Test {
    let streaming_part = plasma_protocol::AssistantPart::Tool {
        id: "call_stream".to_string(),
        name: "shell".to_string(),
        executed: Some(false),
        state: Box::new(plasma_protocol::ToolState::Streaming {
            input: r#"{"command": "cargo test -p pla && echo \"hi\"\tnow"#.to_string(),
        }),
        time: plasma_protocol::MessageTime {
            created: 1_000.0,
            completed: None,
        },
    };
    let running_part = fixture::tool_running(
        "call_run",
        "shell",
        json!({ "command": "cargo test --workspace" }),
        1_100.0,
    );
    let wait_running_part =
        fixture::tool_running("call_wait_run", "shell", json!({ "wait": 30 }), 1_200.0);
    let wait_done_part = fixture::tool_completed(
        "call_wait_done",
        "shell",
        json!({ "wait": 15 }),
        "still running after 15 s",
        1_300.0,
        1_500.0,
    );
    let user_shell_running = fixture::tool_running(
        "shell_user_1",
        "shell",
        json!({ "command": "git status --short" }),
        1_400.0,
    );
    let bg_shell_done = fixture::tool_with_facts(
        "call_bg",
        "shell",
        json!({ "command": "cargo watch -x test", "run_in_background": true }),
        false,
        "Running in the background as task task_bg1",
        json!({ "task_id": "task_bg1" }),
    );

    let mut state = fixture::ready();
    let mut open_msg = fixture::assistant(
        "a_shell_cases",
        1_000.0,
        2_000.0,
        vec![
            streaming_part,
            running_part,
            wait_running_part,
            user_shell_running,
            bg_shell_done,
        ],
    );
    if let plasma_protocol::SessionMessage::Assistant(ref mut a) = open_msg {
        a.time.completed = None;
        a.finish = None;
    }
    let settled_wait_msg = fixture::assistant(
        "a_wait_done",
        950.0,
        990.0,
        vec![wait_done_part, fixture::text("continuing after wait")],
    );
    let echo_shell = plasma_protocol::SessionMessage::Shell(plasma_protocol::ShellMessage {
        id: "msg_shell_echo".to_string(),
        time: plasma_protocol::ShellTime {
            created: 900.0,
            completed: None,
        },
        command: "ls -la".to_string(),
        status: plasma_protocol::ShellStatus::Exited,
        exit: Some(plasma_protocol::ShellExit::Finite(0.0)),
        output: None,
    });
    fixture::load(&mut state, vec![echo_shell, settled_wait_msg, open_msg]);
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let t = Theme::new(color, glyphs);
            for compact in [false, true] {
                let mut renderer = Renderer::new(t);
                renderer.set_compact(compact);
                let total = renderer.measure(&items, 2_500.0, 100);
                let lines = renderer.rows(&items, 0..total);
                let rendered = all_text(&lines);
                assert_no_controls(&lines);
                assert!(
                    lines.iter().all(|l| measured(l) <= 100),
                    "{color:?} {glyphs:?} compact={compact}: width overflow\n{rendered}"
                );
                assert!(rendered.contains("$ ls -la"), "{rendered}");
                assert!(
                    rendered.contains("shell $ cargo test -p pla && echo \"hi\""),
                    "{color:?} {glyphs:?} compact={compact}:\n{rendered}"
                );
                assert!(
                    rendered.contains("1.5s"),
                    "streaming shell should still show elapsed time:\n{rendered}"
                );
                assert!(
                    rendered.contains("shell $ cargo test --workspace"),
                    "{color:?} {glyphs:?} compact={compact}:\n{rendered}"
                );
                assert!(
                    rendered.contains("1.4s"),
                    "running shell should still show elapsed time:\n{rendered}"
                );
                assert!(
                    rendered.contains("shell waiting up to 30s for a background task"),
                    "{color:?} {glyphs:?} compact={compact}:\n{rendered}"
                );
                assert!(
                    !rendered.contains("$ waiting up to 30s"),
                    "wait-only shell must not render a `$ ` prompt:\n{rendered}"
                );
                if !compact {
                    assert!(
                        rendered.contains("shell waiting up to 15s for a background task"),
                        "{color:?} {glyphs:?}:\n{rendered}"
                    );
                }
                assert!(
                    rendered.contains("shell $ git status --short"),
                    "{color:?} {glyphs:?} compact={compact}:\n{rendered}"
                );
                assert!(
                    rendered.contains("$ cargo watch -x test"),
                    "{color:?} {glyphs:?} compact={compact}:\n{rendered}"
                );
                assert!(
                    rendered.contains("started in background"),
                    "{color:?} {glyphs:?} compact={compact}:\n{rendered}"
                );
                if glyphs == GlyphTier::Ascii {
                    assert!(rendered.is_ascii(), "{color:?}: {rendered:?}");
                }
            }
        }
    }
    Ok(())
}

fn render_parts(parts: Vec<plasma_protocol::AssistantPart>, expand: bool) -> String {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "go", 900.0),
            fixture::assistant("msg_a", 1_000.0, 2_000.0, parts),
        ],
    );
    let mut renderer = Renderer::new(theme());
    renderer.set_expand_all(expand);
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let mut lines = transcript::commit_lines(&plan);
    lines.extend(transcript::tail_lines(&plan));
    all_text(&lines)
}

#[test]
fn mcp_calls_expand_to_input_and_result() {
    let call = || {
        fixture::tool_completed(
            "m1",
            "mcp__docs__search",
            json!({ "query": "retry", "limit": 3 }),
            "found 3 pages\nsecond line",
            1_000.0,
            1_100.0,
        )
    };
    let closed = render_parts(vec![call()], false);
    assert!(closed.contains("docs"), "{closed}");
    assert!(closed.contains("search"), "{closed}");
    assert!(!closed.contains("\"query\": \"retry\""), "{closed}");
    let open = render_parts(vec![call()], true);
    assert!(open.contains("\"query\": \"retry\""), "{open}");
    assert!(open.contains("\"limit\": 3"), "{open}");
    assert!(open.contains("found 3 pages"), "{open}");
    assert!(open.contains("second line"), "{open}");
    let failed = render_parts(
        vec![fixture::tool_with_facts(
            "m2",
            "mcp__docs__search",
            json!({ "query": "x" }),
            true,
            "server down",
            json!({}),
        )],
        true,
    );
    assert!(failed.contains("server down"), "{failed}");
    assert!(failed.contains("\"query\": \"x\""), "{failed}");
}

#[test]
fn inline_stream_resize_preserves_every_word_once() {
    let mut renderer = Renderer::new(Theme::new(ColorTier::Mono, GlyphTier::Ascii));
    let paragraph = (0..35)
        .map(|n| format!("At station {n} the observer recorded a steady current near 東京."))
        .collect::<Vec<_>>()
        .join(" ");
    let mut history = Vec::new();
    for (width, suffix, complete) in [
        (31, "", false),
        (83, "", false),
        (19, " more", false),
        (57, " more arrived.", true),
    ] {
        let source = format!("{paragraph}{suffix}");
        let block = std::sync::Arc::new(Block {
            id: BlockId::new("answer", 0),
            version: source.len() as u64,
            kind: BlockKind::Text {
                text: source.clone(),
                streaming: !complete,
            },
            complete,
        });
        let blocks = [block];
        let plan = renderer.plan_inline(&blocks, &[], false, 1.0, width, 3);
        if history.is_empty() {
            let retry = renderer.plan_inline(&blocks, &[], false, 1.0, width, 3);
            assert_eq!(retry.stream_commit, plan.stream_commit);
            assert_eq!(retry.stream_advances, plan.stream_advances);
            assert!(
                !plan.stream_commit.is_empty(),
                "exercise an irreversible partial paragraph commit"
            );
        }
        history.extend(transcript::commit_lines(&plan));
        let all: Vec<_> = history
            .iter()
            .chain(transcript::tail_lines(&plan).iter())
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            all.join(" ").split_whitespace().collect::<Vec<_>>(),
            source.split_whitespace().collect::<Vec<_>>(),
            "width={width}, complete={complete}"
        );
        renderer.mark_streamed(&plan.stream_advances);
        renderer.mark_committed(&plan.commit_ids());
    }
}
