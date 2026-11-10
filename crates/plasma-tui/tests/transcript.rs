//! Transcript rendering: commit eligibility, read-only scrollback, inline
//! subagents, compact tool runs and sanitisation.

mod common;

use common as fixture;
use plasma_protocol::TaskStatus;
use plasma_tui::layout::{measure, measured};
use plasma_tui::overlays::request_zone;
use plasma_tui::sanitise::sanitise;
use plasma_tui::theme::{ColorTier, GlyphTier, Role, Theme};
use plasma_tui::transcript::{self, Fold, Renderer};
use plasma_tui_core::{BlockKind, Msg, SessionStatus, ToolStatus, update};
use ratatui::style::Modifier;
use serde_json::json;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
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
fn a_finished_turn_commits_once_and_the_newest_run_stays_live() -> Test {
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
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);

    assert!(!plan.commit.is_empty(), "the finished turn commits");
    assert!(
        plan.tail.iter().any(|block| block
            .lines
            .iter()
            .any(|line| line_text(line).contains("Read src/upload.ts"))),
        "the newest tool run stays in the viewport: {:?}",
        plan.tail
            .iter()
            .map(|block| all_text(&block.lines))
            .collect::<Vec<_>>()
    );
    let committed = all_text(&transcript::commit_lines(&plan));
    assert!(committed.contains("add retry backoff"));
    assert!(committed.contains("Retry now waits"));

    renderer.mark_committed(&plan.commit_ids());
    let second = renderer.plan(&state.blocks(), &[], false, 5_100.0, 80);
    assert!(
        second.commit.is_empty(),
        "a committed turn is not written twice"
    );
    assert!(
        !all_text(&transcript::tail_lines(&second)).contains("Retry now waits"),
        "committed rows stay in scrollback, not the viewport"
    );
    Ok(())
}

#[test]
fn user_prompts_wrap_at_eighty_columns_on_wide_terminals() {
    let mut state = fixture::ready();
    let prompt = "long prompt ".repeat(25);
    fixture::load(&mut state, vec![fixture::user("msg_u", &prompt, 1_000.0)]);
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 200);
    let lines = transcript::commit_lines(&plan)
        .into_iter()
        .chain(transcript::tail_lines(&plan))
        .collect::<Vec<_>>();
    assert!(lines.len() > 1);
    assert!(
        lines.iter().all(|line| measured(line) <= 80),
        "{:?}",
        all_text(&lines)
    );
}

#[test]
fn a_pending_request_holds_every_commit() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "run the tests", 1_000.0),
            fixture::assistant(
                "msg_a",
                1_100.0,
                2_500.0,
                vec![fixture::text("Running them now.")],
            ),
        ],
    );
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".to_string(),
            requests: vec![fixture::permission("per_1", "shell", "cargo test")],
        },
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], true, 5_000.0, 80);
    assert!(
        plan.commit.is_empty(),
        "a pending permission keeps the conversation beside it"
    );
    assert!(!plan.tail.is_empty());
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

    update(
        &mut state,
        Msg::Event(Box::new(fixture::tool_event(
            "evt_late_called",
            "session.tool.called",
            4_900.0,
        ))),
    );
    update(
        &mut state,
        Msg::Event(Box::new(fixture::tool_event(
            "evt_late",
            "session.tool.success",
            5_000.0,
        ))),
    );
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
    expanded.toggle(Fold::Call("call_1".to_string()));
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
    let lines = transcript::commit_lines(&plan);
    let tail = transcript::tail_lines(&plan);
    assert_no_controls(&lines);
    assert_no_controls(&tail);
    let rendered = format!("{}\n{}", all_text(&lines), all_text(&tail));
    assert!(rendered.contains("before"));
    assert!(rendered.contains("click"), "visible text survives");

    let run = state
        .blocks()
        .into_iter()
        .find(|block| matches!(block.kind, BlockKind::ToolRun(_)))
        .ok_or("the fixture has a tool run")?;
    let mut expanded = Renderer::new(theme());
    expanded.toggle(Fold::Call("call_1".to_string()));
    expanded.toggle(Fold::Call("call_2".to_string()));
    assert_no_controls(&expanded.render_item(transcript::Item::Block(&run), 5_000.0, 80));

    let form = fixture::form("form_1", payload, payload);
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(form);
    let zone = request_zone(&requests, &["ses_1".to_string()], 80, theme());
    assert!(!zone.is_empty());
    assert_no_controls(&zone);
    Ok(())
}

#[test]
fn a_click_expands_one_call_in_place_and_a_second_click_collapses_it() -> Test {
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
    renderer.set_clickable(true);
    let view = |renderer: &mut Renderer| {
        let total = renderer.measure(&items, 5_000.0, 80);
        let rows: Vec<String> = renderer
            .rows(&items, 0..total)
            .iter()
            .map(line_text)
            .collect();
        (rows, renderer.targets(&items, 0..total))
    };
    let (collapsed, targets) = view(&mut renderer);
    assert_eq!(collapsed.len(), targets.len());
    assert_eq!(
        collapsed
            .iter()
            .filter(|row| row.ends_with("… 5 more lines · click to expand"))
            .count(),
        2,
        "{collapsed:?}"
    );
    let row = collapsed
        .iter()
        .position(|row| row.contains("make b"))
        .ok_or("the second call's row")?;
    let fold = targets[row].clone().ok_or("a call row is clickable")?;
    assert_eq!(fold, Fold::Call("call_b".to_string()));
    assert_eq!(
        targets[row + 4],
        Some(fold.clone()),
        "the call's preview and hint toggle it too"
    );

    renderer.toggle(fold.clone());
    let (open, _) = view(&mut renderer);
    assert_eq!(open[..row + 1], collapsed[..row + 1], "rows above stay put");
    assert!(open.iter().any(|row| row.trim() == "line 8"), "{open:?}");
    assert_eq!(
        open.iter().filter(|row| row.contains("more lines")).count(),
        1,
        "the other call stays collapsed: {open:?}"
    );

    renderer.toggle(fold);
    assert_eq!(
        view(&mut renderer).0,
        collapsed,
        "a second click collapses it"
    );
    Ok(())
}

#[test]
fn hints_offer_a_click_only_where_clicks_reach_the_transcript() -> Test {
    let mut state = fixture::ready();
    let output = (1..=6)
        .map(|line| format!("line {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![fixture::tool_completed(
                "call_a",
                "bash",
                json!({ "command": "make" }),
                &output,
                1_000.0,
                1_010.0,
            )],
        )],
    );
    let blocks = state.blocks();
    let item = transcript::Item::Block(&blocks[0]);
    let mut renderer = Renderer::new(theme());
    let inline = all_text(&renderer.render_item(item, 5_000.0, 80));
    assert!(inline.contains("… 3 more lines"), "{inline}");
    assert!(
        !inline.contains("click"),
        "inline captures no clicks: {inline}"
    );
    renderer.set_clickable(true);
    let fullscreen = all_text(&renderer.render_item(item, 5_000.0, 80));
    assert!(
        fullscreen.contains("… 3 more lines · click to expand"),
        "{fullscreen}"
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
        let mut renderer = Renderer::new(theme());
        let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
        plan.commit
            .iter()
            .chain(plan.tail.iter())
            .map(|block| block.lines.iter().map(line_text).collect::<Vec<_>>())
            .find(|lines| {
                lines
                    .iter()
                    .any(|line| line.contains("read") || line.contains("Read"))
            })
            .unwrap_or_default()
    };
    let many = reads(12);
    assert_eq!(many, vec![" ✓ 12 reads · 2.1s".to_string()]);
    let few = reads(3);
    assert_eq!(
        few,
        vec![
            " ✓ Read src/file_0.rs · 2.1s".to_string(),
            String::new(),
            " ✓ Read src/file_1.rs · 2.1s".to_string(),
            String::new(),
            " ✓ Read src/file_2.rs · 2.1s".to_string(),
        ],
        "each call names its file, folds no output and stands apart by a blank row"
    );
    Ok(())
}

#[test]
fn a_mixed_run_lists_five_calls_and_folds_the_rest() -> Test {
    let mut state = fixture::ready();
    let mut content = Vec::new();
    for index in 0..5 {
        content.push(fixture::tool_completed(
            &format!("call_{index}"),
            "read",
            json!({ "path": "src/lib.rs" }),
            "line",
            1_000.0,
            1_500.0,
        ));
    }
    content.push(fixture::tool_completed(
        "call_search",
        "grep",
        json!({ "pattern": "backoff" }),
        "match",
        2_000.0,
        3_100.0,
    ));
    fixture::load(
        &mut state,
        vec![fixture::assistant("msg_a", 1_000.0, 3_200.0, content)],
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let run = plan
        .commit
        .iter()
        .chain(plan.tail.iter())
        .find(|block| all_text(&block.lines).contains("Read src/lib.rs"))
        .ok_or("the run block")?;
    let lines: Vec<String> = run.lines.iter().map(line_text).collect();
    assert_eq!(lines.len(), 10, "{lines:?}");
    assert!(
        lines[..9]
            .iter()
            .step_by(2)
            .all(|line| line == " ✓ Read src/lib.rs · 0.5s"),
        "{lines:?}"
    );
    assert!(
        lines[1..9].iter().step_by(2).all(String::is_empty),
        "{lines:?}"
    );
    assert_eq!(lines[9], "   +1 more · 1 search");
    Ok(())
}

#[test]
fn reasoning_is_dim_italic_behind_a_one_column_margin() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![fixture::reasoning(
                "Retry logic is in upload.ts.",
                1_000.0,
                1_100.0,
            )],
        )],
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let rendered = plan
        .commit
        .iter()
        .flat_map(|block| block.lines.iter())
        .find(|line| line_text(line).contains("Retry logic"))
        .ok_or("reasoning line")?;
    assert!(line_text(rendered).starts_with("   Retry logic"));
    let span = &rendered.spans[2];
    assert!(span.style.add_modifier.contains(Modifier::ITALIC));
    assert_eq!(
        span.style.fg,
        Some(ratatui::style::Color::Rgb(0x8b, 0x90, 0x9c))
    );
    Ok(())
}

#[test]
fn finished_subagents_render_inline_and_running_ones_stay_under_the_composer() -> Test {
    let mut state = fixture::ready();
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
        Msg::SessionLoaded(Box::new(fixture::session("ses_other", None, 3_000.0))),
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
    fixture::load_child(
        &mut state,
        "ses_b",
        vec![fixture::assistant(
            "msg_child",
            2_000.0,
            2_100.0,
            vec![
                fixture::reasoning(
                    "The router mounts the report route early.",
                    2_000.0,
                    2_050.0,
                ),
                fixture::text("GET /api/report has no auth guard."),
            ],
        )],
    );
    let blocks = transcript::subagents(&state.workflow, state.active_session());
    assert_eq!(blocks.len(), 2);
    assert_eq!(transcript::newest_child(&state).as_deref(), Some("ses_b"));

    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &blocks, false, 5_000.0, 100);
    let rendered = format!(
        "{}\n{}",
        all_text(&transcript::commit_lines(&plan)),
        all_text(&transcript::tail_lines(&plan))
    );
    assert!(
        !rendered.contains("🔎") && rendered.contains("✓ explore"),
        "a finished child carries its state mark, never a role emoji: {rendered}"
    );
    assert!(
        !rendered.contains("auth routes"),
        "a running child is drawn under the composer, not in the transcript: {rendered}"
    );
    assert!(
        !rendered.contains("GET /api/report has no auth guard."),
        "the child's narration stays in the child: {rendered}"
    );
    assert!(!rendered.contains("The router mounts"), "{rendered}");
    assert!(rendered.contains("⎿ returned to parent"), "{rendered}");

    let rows = transcript::children(&state);
    assert_eq!(rows.len(), 2, "only this session's children are listed");
    let overlay = transcript::agents_overlay(&state, 0, 80, theme());
    let overlay = all_text(&overlay);
    assert!(overlay.contains("child ses_a"));
    assert!(overlay.contains("child ses_b"));
    Ok(())
}

#[test]
fn a_running_subagent_is_one_header_row_whatever_its_child_streams() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 1_000.0))),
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
                TaskStatus::Running,
                1_000.0,
                1_000.0,
            )],
        },
    );
    fixture::load_child(
        &mut state,
        "ses_a",
        vec![fixture::assistant(
            "msg_child",
            1_000.0,
            1_100.0,
            vec![
                fixture::reasoning("first I read the router", 1_000.0, 1_010.0),
                fixture::text("The router is mounted."),
            ],
        )],
    );
    for visible in [true, false] {
        state.overlays.set_reasoning_visible("ses_1", visible);
        let blocks = transcript::subagents(&state.workflow, state.active_session());
        let mut renderer = Renderer::new(theme());
        let lines = renderer.render_item(transcript::Item::Subagent(&blocks[0]), 5_000.0, 100);
        let text: Vec<String> = lines.iter().map(line_text).collect();
        assert_eq!(text.len(), 1, "{text:?}");
        assert!(
            text[0].contains("explore · auth routes · running · 4.0s"),
            "{text:?}"
        );
    }
    Ok(())
}

#[test]
fn a_finished_subagent_shows_its_answer_once_as_a_bounded_preview() -> Test {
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
    task.agent = Some("web-researcher".to_string());
    task.time.completed = Some(2_000.0);
    let answer =
        "The date is 2026-10-25.\n\nSource one.\n\nSource two.\n\nSource three.\n\nSource four.";
    task.result = Some(format!("{answer}\n\n(released: background job finished)"));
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
    let blocks = transcript::subagents(&state.workflow, state.active_session());
    let mut renderer = Renderer::new(theme());
    let lines = renderer.render_item(transcript::Item::Subagent(&blocks[0]), 5_000.0, 100);
    let text: Vec<String> = lines.iter().map(line_text).collect();
    let joined = text.join("\n");
    assert_eq!(
        joined.matches("The date is 2026-10-25.").count(),
        1,
        "{joined}"
    );
    assert!(
        !joined.contains("I'll start by checking"),
        "no narration: {joined}"
    );
    assert_eq!(text[1], "   ⎿ The date is 2026-10-25.");
    assert_eq!(text[2], "     Source one.");
    assert_eq!(text[4], "   … 3 more lines");
    assert!(text[0].starts_with(" ✓ web-researcher"), "{}", text[0]);
    assert!(text[0].ends_with("web research · 1.0s"), "{}", text[0]);
    assert!(
        !text[0].contains("date"),
        "nothing is glued onto the header row: {}",
        text[0]
    );

    let fold = Fold::Item(blocks[0].id.clone());
    renderer.set_clickable(true);
    let item = transcript::Item::Subagent(&blocks[0]);
    let total = renderer.measure(&[item], 5_000.0, 100);
    assert!(
        renderer
            .targets(&[item], 0..total)
            .iter()
            .all(|target| target.as_ref() == Some(&fold)),
        "every row of a finished subagent toggles it"
    );
    renderer.toggle(fold);
    let detail = all_text(&renderer.render_item(item, 5_000.0, 100));
    assert!(
        detail.contains("Source four."),
        "a click expands the result: {detail}"
    );
    Ok(())
}

#[test]
fn a_finished_subagent_and_its_completion_notice_show_the_answer_once() -> Test {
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
    let answer = "The date is 2026-10-25.";
    task.result = Some(answer.to_string());
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".to_string(),
            tasks: vec![task],
        },
    );
    let notice: plasma_protocol::SessionMessage = serde_json::from_value(serde_json::json!({
        "type": "synthetic",
        "id": "msg_notice",
        "time": { "created": 2_100.0 },
        "description": "web research",
        "text": format!("<subagent sessionID=\"ses_a\" taskID=\"task_a\" state=\"completed\" description=\"web research\">\n{answer}\n</subagent>"),
        "metadata": { "source": "subagent", "childID": "ses_a", "agent": "explore", "state": "completed", "taskID": "task_a" }
    }))?;
    fixture::load(
        &mut state,
        vec![fixture::user("msg_u", "look it up", 900.0), notice],
    );
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.workflow, state.active_session());
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&blocks, &subagents, false, 5_000.0, 100);
    let mut lines = transcript::commit_lines(&plan);
    lines.extend(transcript::tail_lines(&plan));
    let text = all_text(&lines);
    assert_eq!(text.matches(answer).count(), 1, "{text}");
    assert!(!text.contains("<subagent"), "{text}");

    let wraps = renderer.wraps();
    renderer.plan(&blocks, &subagents, false, 6_000.0, 100);
    assert_eq!(
        renderer.wraps(),
        wraps,
        "a finished subagent reuses its rows"
    );
    Ok(())
}

#[test]
fn subagent_role_mark_is_two_cells_in_both_tiers() {
    for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyph, glyph == GlyphTier::Blocks);
        for role in [
            Role::Planner,
            Role::Explore,
            Role::Build,
            Role::Review,
            Role::Verify,
            Role::Run,
        ] {
            let mark = theme.mark(role);
            assert_eq!(mark.cells, 2);
            assert_eq!(measure(&mark.padded()), 2, "{role:?} keeps two cells");
        }
    }
}

#[test]
fn a_streaming_fence_is_not_highlighted_and_a_table_holds() {
    let mut renderer = Renderer::new(theme());
    let fence = "```rust\nfn main() {\n    println!(\"hi\");\n";
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let streaming = renderer
        .markdown_mut()
        .render(&block, fence, false, 60, theme(), true);
    assert_eq!(
        renderer.markdown_mut().highlighter().computed(),
        0,
        "an open fence renders plain"
    );
    assert!(
        !renderer.markdown_mut().highlighter().loaded(),
        "no syntax set loads before a fence is highlighted"
    );
    assert!(!all_text(&streaming).contains("```"));
    let closed =
        renderer
            .markdown_mut()
            .render(&block, &format!("{fence}```"), true, 60, theme(), true);
    assert!(renderer.markdown_mut().highlighter().computed() > 0);
    assert!(renderer.markdown_mut().highlighter().loaded());
    assert!(all_text(&closed).contains("fn main"));

    let table = "| name | state |\n| --- | --- |\n| a | running |";
    let streamed =
        Renderer::new(theme())
            .markdown_mut()
            .render(&block, table, false, 60, theme(), true);
    assert!(
        !all_text(&streamed).contains("running"),
        "a table holds until it closes"
    );
    let settled =
        Renderer::new(theme())
            .markdown_mut()
            .render(&block, table, true, 60, theme(), true);
    assert!(all_text(&settled).contains("running"));
}

#[test]
fn a_tight_list_carries_its_markers() {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let lines = Renderer::new(theme()).markdown_mut().render(
        &block,
        "- one\n- two\n\n1. first\n2. second",
        true,
        40,
        theme(),
        true,
    );
    let text = all_text(&lines);
    assert!(text.contains("• one"), "{text}");
    assert!(text.contains("• two"), "{text}");
    assert!(text.contains("1. first"), "{text}");
    assert!(text.contains("2. second"), "{text}");
}

#[test]
fn a_closed_fence_highlights_while_the_block_still_streams() {
    let mut renderer = Renderer::new(theme());
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let text = "```rust\nfn main() {}\n```\n\nStill streaming";
    let lines = renderer
        .markdown_mut()
        .render(&block, text, false, 60, theme(), true);
    assert!(
        renderer.markdown_mut().highlighter().computed() > 0,
        "a fence that closed before the open tail is highlighted"
    );
    assert!(all_text(&lines).contains("Still streaming"));
}

#[test]
fn a_streaming_tail_keeps_the_blank_line_after_the_frozen_prefix() {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let text = "First paragraph.\n\nSecond paragraph streams";
    let mut renderer = Renderer::new(theme());
    let live = renderer
        .markdown_mut()
        .render(&block, text, false, 60, theme(), true);
    assert!(
        all_text(&live).contains("First paragraph.\n\nSecond paragraph streams"),
        "the live tail must keep its paragraph break: {:?}",
        all_text(&live)
    );
    let closed =
        Renderer::new(theme())
            .markdown_mut()
            .render(&block, text, true, 60, theme(), true);
    assert_eq!(all_text(&live), all_text(&closed));
}

#[test]
fn a_streaming_tail_matches_the_closed_render_across_blocks() {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let samples = [
        "## Title\n\nA paragraph.\n\nAnother paragraph.",
        "- one\n- two\n\nAfter the list.",
        "> quoted\n\nAfter the quote.",
        "```rust\nfn main() {}\n```\n\nAfter the fence.",
    ];
    for sample in samples {
        let live =
            Renderer::new(theme())
                .markdown_mut()
                .render(&block, sample, false, 60, theme(), true);
        let closed =
            Renderer::new(theme())
                .markdown_mut()
                .render(&block, sample, true, 60, theme(), true);
        assert_eq!(
            all_text(&live),
            all_text(&closed),
            "streaming and closed renders must agree for {sample:?}"
        );
    }
}

#[test]
fn stable_prefix_is_not_parsed_twice() {
    let mut renderer = Renderer::new(theme());
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let first = "First paragraph is stable.\n\n";
    let _ = renderer
        .markdown_mut()
        .render(&block, first, false, 60, theme(), true);
    let parses_after_prefix = renderer.markdown_mut().parses();
    let _ = renderer.markdown_mut().render(
        &block,
        &format!("{first}Second paragraph streams."),
        false,
        60,
        theme(),
        true,
    );
    let parsed_tail = renderer.markdown_mut().parses() - parses_after_prefix;
    assert_eq!(parsed_tail, 1, "only the open tail re-parses");
}

#[test]
fn no_spinner_and_a_one_column_prose_margin() -> Test {
    let spinner = [
        '⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏', '◐', '◓', '◑', '◒',
    ];
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "hello", 1_000.0),
            fixture::assistant(
                "msg_a",
                1_000.0,
                2_000.0,
                vec![
                    fixture::reasoning("thinking", 1_000.0, 1_100.0),
                    fixture::tool_running(
                        "call_1",
                        "bash",
                        json!({ "command": "cargo test" }),
                        1_200.0,
                    ),
                    fixture::text("Answer text keeps one column of margin."),
                ],
            ),
        ],
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let rendered = format!(
        "{}\n{}",
        all_text(&transcript::commit_lines(&plan)),
        all_text(&transcript::tail_lines(&plan))
    );
    for glyph in spinner {
        assert!(
            !rendered.contains(glyph),
            "no spinner glyph {glyph} may render"
        );
    }
    for line in transcript::tail_lines(&plan) {
        let text = line_text(&line);
        if text.contains("Answer text") || text.contains("thinking") {
            assert!(
                text.starts_with("   ") && !text.starts_with("    "),
                "prose sits in the gutter and the prose indent: {text:?}"
            );
        }
    }
    let live = transcript::tail_lines(&plan)
        .into_iter()
        .find(|line| line_text(line).contains("Running cargo test"))
        .ok_or("live row")?;
    assert_eq!(
        live.spans[1].style.fg,
        Some(ratatui::style::Color::Rgb(0xe9, 0xa1, 0x3b))
    );
    assert!(
        !line_text(&live).contains('✓'),
        "a live run carries no glyph"
    );
    Ok(())
}

#[test]
fn running_sessions_mark_the_child_state() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session("ses_a", Some("ses_1"), 1_000.0))),
    );
    state.sessions.set_status("ses_a", SessionStatus::Running);
    let rows = transcript::children(&state);
    assert!(rows[0].running);
    Ok(())
}

#[test]
fn sanitise_strips_control_and_keeps_layout() {
    let input = "a\u{1b}[201~b\nc\td\u{1b}]52;c;e\u{07}f";
    assert_eq!(sanitise(input), "ab\nc\tdf");
    assert_eq!(sanitise("\u{1b}[31mred\u{1b}[0m"), "red");
}

#[test]
fn a_tool_status_error_uses_the_failure_state() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![fixture::tool_failed(
                "call_1",
                "bash",
                json!({ "command": "false" }),
                "exit 1",
                1_000.0,
                1_200.0,
            )],
        )],
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let line = plan
        .commit
        .iter()
        .chain(plan.tail.iter())
        .flat_map(|block| block.lines.iter())
        .find(|line| line_text(line).contains("Shell false"))
        .ok_or("run line")?;
    assert!(line_text(line).contains('✗'));
    assert_eq!(
        line.spans[1].style.fg,
        Some(ratatui::style::Color::Rgb(0xef, 0x6f, 0x6b))
    );
    let rows =
        all_text(&transcript::commit_lines(&plan)) + &all_text(&transcript::tail_lines(&plan));
    assert!(
        rows.contains("✗ Shell false · 0.2s\n   exit 1"),
        "the error hangs under the call: {rows}"
    );
    let status = state
        .blocks()
        .into_iter()
        .find_map(|block| match &block.kind {
            BlockKind::ToolRun(run) => run.calls.first().map(|call| call.status),
            _ => None,
        });
    assert_eq!(status, Some(ToolStatus::Error));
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
            fixture::assistant(
                "msg_a2",
                310.0,
                400.0,
                vec![
                    fixture::text("second turn"),
                    fixture::tool_completed(
                        "call_read",
                        "read",
                        json!({ "path": "src/lib.rs" }),
                        "ok",
                        320.0,
                        330.0,
                    ),
                ],
            ),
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
    let subagents = transcript::subagents(&state.workflow, state.active_session());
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

    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&blocks, &subagents, false, 5_000.0, 100);
    let committed: Vec<String> = plan.commit_ids().iter().map(ToString::to_string).collect();
    let at = committed
        .iter()
        .position(|id| id == "subagent:task_a:0")
        .ok_or("the finished subagent commits")?;
    assert!(
        committed.iter().position(|id| id == "msg_u2:0") > Some(at),
        "commits keep transcript order: {committed:?}"
    );
    Ok(())
}

#[test]
fn a_subagent_shows_once_and_its_runs_other_calls_keep_their_rows() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a1",
            110.0,
            200.0,
            vec![
                fixture::tool_completed(
                    "call_read",
                    "read",
                    json!({ "path": "src/lib.rs" }),
                    "ok",
                    112.0,
                    115.0,
                ),
                fixture::tool_completed(
                    "call_spawn",
                    "subagent",
                    json!({ "description": "auth routes" }),
                    "done",
                    120.0,
                    190.0,
                ),
            ],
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
                "auth routes",
                TaskStatus::Completed,
                125.0,
                180.0,
            )],
        },
    );
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.workflow, state.active_session());
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&blocks, &subagents, false, 5_000.0, 100);
    let mut lines = transcript::commit_lines(&plan);
    lines.extend(transcript::tail_lines(&plan));
    let text = all_text(&lines);
    assert_eq!(text.matches("auth routes").count(), 1, "{text}");
    assert!(text.contains("src/lib.rs"), "{text}");
    Ok(())
}

#[test]
fn only_the_active_sessions_requests_or_an_unwritten_page_hold_commits() -> Test {
    let mut state = fixture::ready();
    assert!(
        plasma_tui::runtime::holds_commits(&state, None),
        "nothing commits before the session's page is written"
    );
    assert!(!plasma_tui::runtime::holds_commits(&state, Some("ses_1")));
    let mut child = fixture::permission("per_child", "bash", "ls");
    child.session_id = "ses_child".to_string();
    state.requests.queue_permission(child);
    assert!(
        !plasma_tui::runtime::holds_commits(&state, Some("ses_1")),
        "a request another session owns cannot be answered here and never blocks"
    );
    state
        .requests
        .queue_permission(fixture::permission("per_1", "bash", "cargo test"));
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
        state: plasma_protocol::ToolState::Completed {
            input,
            content: vec![plasma_protocol::ToolContent::Text {
                text: "Wrote the file.".to_string(),
            }],
            metadata: Some(json!({ "files": files })),
        },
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

/// The completed write the server returns, recorded by
/// `packages/core/test/tool-write.test.ts`, which fails when the tool's
/// result no longer has this shape.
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
        text.contains(&" ✓ Write src/new.rs:1-2 +2 −0 · 0.4s".to_string()),
        "{text:?}"
    );
    assert!(text.contains(&"   + fn a() {}".to_string()), "{text:?}");
    let added = lines
        .iter()
        .find(|line| line_text(line) == "   + fn b() {}")
        .ok_or("an added row")?;
    assert_eq!(
        added.spans[1].style.fg,
        theme().fg(plasma_tui::theme::TextRole::DiffAdded)
    );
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
    assert_eq!(
        styled(added, TextRole::DiffAdded),
        "  +     let attempts = ;"
    );
    let text: Vec<String> = lines.iter().map(line_text).collect();
    assert!(
        text.contains(&" ✓ Edit src/retry.rs +1 −1 · 0.4s".to_string()),
        "{text:?}"
    );
    assert!(
        !text.iter().any(|line| line.contains("fn retry")),
        "the compact diff drops context"
    );
    Ok(())
}

#[test]
fn command_output_collapses_to_its_first_lines_with_an_expand_hint() -> Test {
    let mut state = fixture::ready();
    let output = (1..=10)
        .map(|index| format!("line {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![fixture::tool_completed(
                "call_s",
                "shell",
                json!({ "command": "cargo test\n--quiet" }),
                &output,
                1_000.0,
                1_050.0,
            )],
        )],
    );
    let text: Vec<String> = render_all(&state).iter().map(line_text).collect();
    let at = text
        .iter()
        .position(|line| line == " ✓ Shell cargo test")
        .ok_or(format!(
            "a header with the first command line and no sub-0.1s time: {text:?}"
        ))?;
    assert_eq!(
        text[at + 1..at + 5],
        [
            "   ⎿ line 1".to_string(),
            "     line 2".to_string(),
            "     line 3".to_string(),
            "     … 7 more lines".to_string()
        ]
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
        .position(|l| l == " ✓ Shell git status")
        .ok_or(joined.clone())?;
    assert_eq!(text[ok + 1], "   ⎿ M a.rs");
    let none = text
        .iter()
        .position(|l| l == " ✓ Shell true")
        .ok_or(joined.clone())?;
    assert!(text.get(none + 1).is_none_or(|l| l.is_empty()), "{joined}");
    let bad = text
        .iter()
        .position(|l| l == " ✗ Shell cargo build · exit 101")
        .ok_or(joined.clone())?;
    assert_eq!(text[bad + 1], "   ⎿ error: boom");
    Ok(())
}

#[test]
fn an_mcp_call_shows_its_server_and_tool_name() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![fixture::tool_completed(
                "call_m",
                "mcp__github__create_issue",
                json!({ "path": "x" }),
                "ok",
                1_000.0,
                1_050.0,
            )],
        )],
    );
    let text: Vec<String> = render_all(&state).iter().map(line_text).collect();
    assert!(
        text.iter()
            .any(|l| l.starts_with(" ✓ github › create_issue")),
        "{text:?}"
    );
    Ok(())
}

#[test]
fn the_working_line_spins_above_the_composer_while_the_session_runs() -> Test {
    let open = |content: Vec<plasma_protocol::AssistantPart>| {
        let mut message = fixture::assistant("msg_a", 1_000.0, 2_000.0, content);
        if let plasma_protocol::SessionMessage::Assistant(assistant) = &mut message {
            assistant.time.completed = None;
            assistant.time.streamed = None;
            assistant.finish = None;
        }
        message
    };
    let reasoning = plasma_protocol::AssistantPart::Reasoning {
        text: "weighing the retry policy".to_string(),
        time: Some(plasma_protocol::ReasoningTime {
            created: 1_500.0,
            completed: None,
        }),
    };
    for visible in [true, false] {
        let mut state = fixture::ready();
        state.overlays.set_reasoning_visible("ses_1", visible);
        fixture::load(&mut state, vec![open(vec![reasoning.clone()])]);
        assert!(
            working(&state, 4_700.0).is_none(),
            "an idle session never works"
        );
        state.sessions.set_status("ses_1", SessionStatus::Running);
        let line = working(&state, 4_700.0).ok_or("a working line")?;
        assert!(
            line_text(&line).ends_with("Thinking… · 3.7s · ctrl+c to interrupt"),
            "{}",
            line_text(&line)
        );
        assert_eq!(
            line.spans[1].style,
            theme().style(plasma_tui::theme::TextRole::Thinking)
        );

        fixture::load(
            &mut state,
            vec![open(vec![reasoning.clone(), fixture::text("Done.")])],
        );
        let line = working(&state, 4_700.0).ok_or("still working")?;
        assert!(
            line_text(&line).contains("Writing…"),
            "{}",
            line_text(&line)
        );
    }
    let mut state = fixture::ready();
    fixture::load(&mut state, vec![open(Vec::new())]);
    state.sessions.set_status("ses_1", SessionStatus::Running);
    let line = working(&state, 2_000.0).ok_or("an empty step thinks")?;
    assert!(
        line_text(&line).contains("Thinking… · 1.0s"),
        "{}",
        line_text(&line)
    );
    Ok(())
}

fn tool_part(id: &str, state: plasma_protocol::ToolState) -> plasma_protocol::AssistantPart {
    plasma_protocol::AssistantPart::Tool {
        id: id.to_string(),
        name: "shell".to_string(),
        executed: None,
        state,
        time: plasma_protocol::MessageTime {
            created: 1_200.0,
            completed: None,
        },
    }
}

#[test]
fn the_working_line_says_working_while_a_tool_runs_and_never_names_it() -> Test {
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
    for (colors, glyphs) in [
        (ColorTier::TrueColor, GlyphTier::Blocks),
        (ColorTier::Ansi256, GlyphTier::Blocks),
        (ColorTier::Ansi16, GlyphTier::Ascii),
        (ColorTier::Mono, GlyphTier::Ascii),
    ] {
        let theme = Theme::new(colors, glyphs, true);
        let label = |parts: Vec<plasma_protocol::AssistantPart>| -> Result<String, Box<dyn Error>> {
            let mut state = fixture::ready();
            fixture::load(&mut state, vec![open(parts)]);
            state.sessions.set_status("ses_1", SessionStatus::Running);
            let line = plasma_tui::agents::working(&state, 4_700.0, "ctrl+c", 100, theme)
                .ok_or("a working line")?;
            Ok(line_text(&line))
        };
        let word = |word: &str| format!("{word}{}", theme.ellipsis());
        let tail = format!(
            "{sep}3.7s{sep}ctrl+c to interrupt",
            sep = format_args!(" {} ", theme.separator())
        );
        let thinking = label(vec![done("t1")])?;
        assert!(
            thinking.contains(&format!("{}{tail}", word("Thinking"))),
            "{thinking}"
        );
        let working = label(vec![running("t1")])?;
        assert!(
            working.contains(&format!("{}{tail}", word("Working"))),
            "{working}"
        );
        assert!(
            !working.contains("cargo") && !working.contains("shell"),
            "{working}"
        );
        let parallel = label(vec![done("t1"), running("t2"), running("t3")])?;
        assert!(parallel.contains(&word("Working")), "{parallel}");
        let one_left = label(vec![done("t1"), done("t2"), running("t3")])?;
        assert!(one_left.contains(&word("Working")), "{one_left}");
        let between = label(vec![done("t1"), done("t2")])?;
        assert!(between.contains(&word("Thinking")), "{between}");
        let streaming_args = label(vec![tool_part(
            "t1",
            plasma_protocol::ToolState::Streaming {
                input: "{\"command\":\"ca".to_string(),
            },
        )])?;
        assert!(
            streaming_args.contains(&word("Thinking")),
            "{streaming_args}"
        );
        let writing = label(vec![done("t1"), fixture::text("All done.")])?;
        assert!(writing.contains(&word("Writing")), "{writing}");
    }
    let mut state = fixture::ready();
    fixture::load(&mut state, vec![open(vec![running("t1")])]);
    state.sessions.set_status("ses_1", SessionStatus::Running);
    let line = working(&state, 4_700.0).ok_or("a working line")?;
    assert_eq!(
        line.spans[1].style,
        theme().style(plasma_tui::theme::TextRole::Running),
        "Working is a running state, not the thinking colour"
    );
    Ok(())
}

#[test]
fn streaming_reasoning_wraps_like_the_whole_text_at_every_delta() {
    use plasma_tui::layout::wrap_text;
    let mut renderer = Renderer::new(theme());
    let id = plasma_tui_core::BlockId::new("msg_r", 0);
    let stream = "Thinking about the retry loop.\n\nThe backoff doubles each attempt, \
                  so the third attempt waits four times the base delay.\n\tThen the \
                  jitter keeps clients apart.\nDone.";
    let style = theme().reasoning_style();
    let mut text = String::new();
    for value in stream.chars() {
        text.push(value);
        assert_eq!(
            renderer.reasoning_lines(&id, &text, false, 24),
            wrap_text(&text, 24, style),
            "after {text:?}"
        );
    }
    // A narrower view or a rewritten prefix rewraps from the start.
    assert_eq!(
        renderer.reasoning_lines(&id, &text, false, 16),
        wrap_text(&text, 16, style)
    );
    let rewritten = text.replacen("retry", "retrying", 1);
    assert_eq!(
        renderer.reasoning_lines(&id, &rewritten, false, 16),
        wrap_text(&rewritten, 16, style)
    );
    assert_eq!(
        renderer.reasoning_lines(&id, &rewritten, true, 16),
        wrap_text(&rewritten, 16, style)
    );
}

#[test]
fn prose_wraps_at_eighty_columns_and_code_keeps_its_width() {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let prose = "word ".repeat(60);
    let code = "x".repeat(120);
    let lines = Renderer::new(theme()).markdown_mut().render(
        &block,
        &format!("{prose}\n\n- {prose}\n\n```\n{code}\n```"),
        true,
        200,
        theme(),
        true,
    );
    let text: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    let surface =
        |line: &ratatui::text::Line<'_>| line.spans.iter().any(|span| span.style.bg.is_some());
    assert!(
        lines
            .iter()
            .filter(|line| !surface(line))
            .all(|line| measured(line) <= 80),
        "{text:#?}"
    );
    assert!(
        text.iter().any(|line| line.contains(&code)),
        "code is not wrapped: {text:#?}"
    );
    let panel: Vec<&ratatui::text::Line<'_>> = lines.iter().filter(|line| surface(line)).collect();
    assert_eq!(
        panel.len(),
        3,
        "a top row, the code and a closing row: {text:#?}"
    );
    assert!(
        panel
            .iter()
            .all(|line| measured(line) == measured(panel[0])),
        "{text:#?}"
    );
}

#[test]
fn top_level_headings_sit_centred_between_rules() -> Result<(), Box<dyn Error>> {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let lines = Renderer::new(theme()).markdown_mut().render(
        &block,
        "# Plan\n\n## Steps\n\n### Detail",
        true,
        40,
        theme(),
        true,
    );
    let text: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    let h1 = text
        .iter()
        .find(|line| line.contains(" Plan "))
        .ok_or("h1")?;
    assert!(h1.starts_with('━') && h1.ends_with('━'), "{h1}");
    assert_eq!(measured(&ratatui::text::Line::from(h1.as_str())), 40);
    let left = h1.chars().take_while(|c| *c == '━').count();
    let right = h1.chars().rev().take_while(|c| *c == '━').count();
    assert!(left.abs_diff(right) <= 1, "{h1}");
    let h2 = text
        .iter()
        .find(|line| line.contains(" Steps "))
        .ok_or("h2")?;
    assert!(h2.starts_with('─') && h2.ends_with('─'), "{h2}");
    assert!(text.iter().any(|line| line == "Detail"), "{text:#?}");

    let long = "A heading far too long to fit between two rules";
    let wrapped = Renderer::new(theme()).markdown_mut().render(
        &block,
        &format!("# {long}"),
        true,
        30,
        theme(),
        true,
    );
    let last: String = wrapped
        .last()
        .ok_or("rule")?
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(last, "━".repeat(30));
    Ok(())
}

#[test]
fn wrapped_list_items_and_quotes_hang_under_their_marker() {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    let long = "word ".repeat(30);
    let lines = Renderer::new(theme()).markdown_mut().render(
        &block,
        &format!("- {long}\n  - {long}\n\n> {long}"),
        true,
        200,
        theme(),
        true,
    );
    let text: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    assert!(
        text.iter().any(|line| line.starts_with("  word")),
        "{text:#?}"
    );
    assert!(
        text.iter().any(|line| line.starts_with("  • word")),
        "{text:#?}"
    );
    assert!(
        text.iter().any(|line| line.starts_with("    word")),
        "{text:#?}"
    );
    assert_eq!(
        text.iter()
            .filter(|line| line.starts_with("│ word"))
            .count(),
        2,
        "{text:#?}"
    );
}

fn md(text: &str, theme: Theme) -> Vec<String> {
    let block = plasma_tui_core::BlockId::new("msg_a", 0);
    Renderer::new(theme)
        .markdown_mut()
        .render(&block, text, true, 60, theme, true)
        .iter()
        .map(line_text)
        .collect()
}

#[test]
fn links_are_clickable_and_always_name_their_host() -> Test {
    use plasma_tui::link;
    let on = theme().with_links(true);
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
    assert!(
        !off.contains("(https://e.org)"),
        "a url is not repeated: {off}"
    );
    Ok(())
}

#[test]
fn untrusted_tag_characters_cannot_forge_a_link() {
    assert_eq!(sanitise("a\u{e007f}\u{e0068}\u{e0074}b"), "ab");
}

#[test]
fn inline_code_sits_on_a_background_except_in_mono() {
    use plasma_tui::theme::TextRole;
    let dark = theme().style(TextRole::InlineCode).bg;
    let light = theme()
        .with_light_background(true)
        .style(TextRole::InlineCode)
        .bg;
    assert!(dark.is_some() && light.is_some() && dark != light);
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Blocks, true);
    assert_eq!(mono.style(TextRole::InlineCode).bg, None);
}

#[test]
fn task_lists_draw_boxes() {
    let text = md("- [x] done\n- [ ] todo\n  - [ ] nested", theme());
    assert!(text.iter().any(|line| line == "☑ done"), "{text:#?}");
    assert!(text.iter().any(|line| line == "☐ todo"), "{text:#?}");
    assert!(text.iter().any(|line| line == "  ☐ nested"), "{text:#?}");
    let ascii = md(
        "- [x] done",
        Theme::new(ColorTier::Mono, GlyphTier::Ascii, false),
    );
    assert!(ascii.iter().any(|line| line == "[x] done"), "{ascii:#?}");
}

#[test]
fn alert_and_named_quotes_become_callout_boxes() {
    let alert = md("> [!WARNING]\n> Careful here.", theme());
    assert!(alert[0].starts_with("╭─ Warning ─"), "{alert:#?}");
    assert!(
        alert.iter().any(|line| line == "│ Careful here."),
        "{alert:#?}"
    );
    assert!(
        alert.iter().any(|line| line.starts_with("╰─")),
        "{alert:#?}"
    );

    let named = md("> **Note:** keep it short.", theme());
    assert!(named[0].starts_with("╭─ Note ─"), "{named:#?}");
    assert!(
        named.iter().any(|line| line == "│ keep it short."),
        "{named:#?}"
    );

    let plain = md("> just a quote", theme());
    assert_eq!(plain, vec!["│ just a quote".to_string()]);
}

fn working(state: &plasma_tui_core::AppState, now: f64) -> Option<ratatui::text::Line<'static>> {
    plasma_tui::agents::working(state, now, "ctrl+c", 80, theme())
}

#[test]
fn a_long_command_wraps_under_its_name_and_ends_at_the_prose_edge() -> Test {
    let mut state = fixture::ready();
    let command = format!(
        "cd /tmp/project && {}",
        "ls -lT apps/website/src/components/home/decides.tsx ".repeat(8)
    );
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_000.0,
            2_000.0,
            vec![fixture::tool_completed(
                "call_s",
                "shell",
                json!({ "command": command }),
                "ok",
                1_000.0,
                3_500.0,
            )],
        )],
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 240);
    let lines: Vec<String> = plan
        .commit
        .iter()
        .chain(plan.tail.iter())
        .flat_map(|block| block.lines.iter().map(line_text))
        .collect();
    let at = lines
        .iter()
        .position(|line| line.starts_with(" ✓ Shell cd /tmp/project"))
        .ok_or(format!("{lines:#?}"))?;
    let header = &lines[at..at + 3];
    assert!(lines.iter().all(|line| measure(line) <= 83), "{lines:#?}");
    assert!(
        header[1].starts_with("   ") && header[2].starts_with("   "),
        "{header:#?}"
    );
    assert!(
        header[2].contains('…') && header[2].ends_with("· 2.5s"),
        "{header:#?}"
    );
    assert!(
        !lines[at + 3].starts_with("   ls"),
        "at most three rows: {lines:#?}"
    );
    Ok(())
}

#[test]
fn a_mermaid_fence_waits_for_its_diagram_then_draws_it() -> Test {
    let mut state = fixture::ready();
    let source = "graph LR\n  A[Start] --> B[End]";
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "draw the flow", 1_000.0),
            fixture::assistant(
                "msg_a",
                1_100.0,
                2_500.0,
                vec![fixture::text(&format!(
                    "The flow:\n\n```mermaid\n{source}\n```"
                ))],
            ),
        ],
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let committed = all_text(&transcript::commit_lines(&plan));
    assert!(committed.contains("draw the flow"), "{committed}");
    assert!(
        !committed.contains("The flow"),
        "a block waiting on a diagram is not written to scrollback: {committed}"
    );
    assert!(all_text(&transcript::tail_lines(&plan)).contains("A[Start] --> B[End]"));
    renderer.mark_committed(&plan.commit_ids());

    let wanted = renderer.take_diagrams();
    let [(asked, width)] = wanted.as_slice() else {
        return Err(format!("one layout is asked for: {wanted:?}").into());
    };
    assert_eq!(asked, source);
    assert!(
        renderer.take_diagrams().is_empty(),
        "a layout is asked for once"
    );

    let diagram = serde_json::from_value(json!({
        "kind": "flowchart",
        "lines": [[
            { "text": "╭─────╮", "style": "nodeBorder" },
            { "text": "──▶", "style": "edge" },
            { "text": "Start", "style": "node", "italic": true }
        ]]
    }))?;
    renderer.insert_diagram(asked.clone(), *width, Some(diagram));
    let plan = renderer.plan(&state.blocks(), &[], false, 5_100.0, 80);
    let committed = all_text(&transcript::commit_lines(&plan));
    assert!(committed.contains("╭─────╮──▶Start"), "{committed}");
    assert!(!committed.contains("A[Start]"), "{committed}");
    Ok(())
}

#[test]
fn a_silent_shell_command_draws_only_its_row() -> Test {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u", "touch it", 1_000.0),
            fixture::assistant(
                "msg_a",
                1_100.0,
                2_500.0,
                vec![fixture::tool_completed(
                    "call_1",
                    "shell",
                    json!({ "command": "touch smoke" }),
                    "(no output)",
                    1_200.0,
                    1_300.0,
                )],
            ),
        ],
    );
    let plan = Renderer::new(theme()).plan(&state.blocks(), &[], false, 5_000.0, 80);
    let text = format!(
        "{}\n{}",
        all_text(&transcript::commit_lines(&plan)),
        all_text(&transcript::tail_lines(&plan))
    );
    assert!(text.contains("Shell touch smoke"), "{text}");
    assert!(!text.contains("(no output)"), "{text}");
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
