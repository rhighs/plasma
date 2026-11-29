//! Compact tool calls: the steps of one answer fold to one summary row that
//! names what ran, open on click, and the calls still running show under it.

mod common;

use common as fixture;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{AppState, Block, BlockKind};
use serde_json::json;
use std::sync::Arc;

fn rows(state: &AppState, renderer: &mut Renderer) -> Vec<String> {
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 100);
    let mut lines = transcript::commit_lines(&plan);
    lines.extend(transcript::tail_lines(&plan));
    lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect()
}

fn answer(state: &mut AppState, last: plasma_protocol::AssistantPart) {
    let call = |id: &str, name: &str, input: serde_json::Value, at: f64| {
        fixture::tool_completed(id, name, input, "ok", at, at + 100.0)
    };
    fixture::load(
        state,
        vec![
            fixture::user("u1", "go", 900.0),
            fixture::assistant(
                "a1",
                1_000.0,
                1_500.0,
                vec![
                    call("c1", "shell", json!({ "command": "ls" }), 1_000.0),
                    call("c2", "read", json!({ "path": "a.rs" }), 1_100.0),
                ],
            ),
            fixture::assistant(
                "a2",
                1_600.0,
                2_000.0,
                vec![
                    call("c3", "mcp__endurance__ticket_get", json!({}), 1_600.0),
                    call("c4", "mcp__endurance__doc_get", json!({}), 1_700.0),
                    call("c5", "shell", json!({ "command": "pwd" }), 1_800.0),
                    last,
                ],
            ),
            fixture::assistant("a3", 2_100.0, 2_200.0, vec![fixture::text("done")]),
        ],
    );
}

fn read_b() -> plasma_protocol::AssistantPart {
    fixture::tool_completed(
        "c6",
        "read",
        json!({ "path": "b.rs" }),
        "ok",
        1_900.0,
        2_000.0,
    )
}

#[test]
fn the_steps_of_one_answer_fold_to_one_summary_in_both_glyph_tiers() {
    let mut state = fixture::ready();
    answer(&mut state, read_b());
    let runs: Vec<usize> = state
        .blocks()
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::ToolRun(run) => Some(run.calls.len()),
            _ => None,
        })
        .collect();
    assert_eq!(runs, [6], "both steps join into one run");
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyphs);
        let mut renderer = Renderer::new(theme);
        renderer.set_compact(true);
        renderer.set_clickable(true);
        let shown = rows(&state, &mut renderer);
        let summary = format!(
            "{} ran 2 commands, read 2 files, called endurance 2 times",
            theme.check()
        );
        assert!(shown.iter().any(|l| l.contains(&summary)), "{shown:#?}");
        assert!(!shown.iter().any(|l| l.contains("pwd")), "{shown:#?}");
    }
    let mut full = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks));
    let shown = rows(&state, &mut full);
    assert!(
        !shown.iter().any(|l| l.contains("ran 2 commands")),
        "{shown:#?}"
    );
}

#[test]
fn a_running_call_shows_under_the_summary_of_the_finished_ones() {
    let mut state = fixture::ready();
    answer(
        &mut state,
        fixture::tool_running("c6", "shell", json!({ "command": "cargo test" }), 1_900.0),
    );
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks));
    renderer.set_compact(true);
    renderer.set_clickable(true);
    let shown = rows(&state, &mut renderer);
    assert!(
        shown
            .iter()
            .any(|l| l.contains("ran 2 commands, read 1 file, called endurance 2 times")),
        "{shown:#?}"
    );
    assert!(
        shown.iter().any(|l| l.contains("shell  3.1s")),
        "{shown:#?}"
    );
    assert!(
        !shown.iter().any(|l| l.contains("cargo test")),
        "{shown:#?}"
    );
}

#[test]
fn a_click_on_the_summary_row_opens_and_closes_the_run() -> Result<(), String> {
    let mut state = fixture::ready();
    answer(&mut state, read_b());
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks));
    renderer.set_compact(true);
    renderer.set_clickable(true);
    let summary = "ran 2 commands, read 2 files, called endurance 2 times";
    let click = |renderer: &mut Renderer| -> Result<Vec<String>, String> {
        let total = renderer.measure(&items, 5_000.0, 100);
        let rows: Vec<String> = renderer
            .rows(&items, 0..total)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        let fold = rows
            .iter()
            .position(|l| l.contains(summary))
            .and_then(|i| renderer.targets(&items, 0..total)[i].clone())
            .ok_or(format!("the summary row is clickable: {rows:#?}"))?;
        renderer.toggle(fold);
        let total = renderer.measure(&items, 5_000.0, 100);
        Ok(renderer
            .rows(&items, 0..total)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect())
    };
    let open = click(&mut renderer)?;
    let group = open
        .iter()
        .find(|l| l.contains(summary))
        .ok_or("missing summary")?;
    let command = open
        .iter()
        .find(|l| l.contains("pwd"))
        .ok_or("missing command")?;
    assert_eq!(
        command.len() - command.trim_start().len(),
        group.len() - group.trim_start().len() + 2
    );
    let closed = click(&mut renderer)?;
    assert!(!closed.iter().any(|l| l.contains("pwd")), "{closed:#?}");
    assert!(closed.iter().any(|l| l.contains(summary)), "{closed:#?}");
    Ok(())
}

fn steps(count: usize) -> Vec<plasma_protocol::SessionMessage> {
    let mut messages = vec![fixture::user("u1", "go", 900.0)];
    for step in 0..count {
        let at = 1_000.0 + step as f64 * 10.0;
        let calls = (0..3).map(|k| {
            let id = format!("c{step}_{k}");
            fixture::tool_completed(&id, "shell", json!({ "command": "ls" }), "x", at, at + 1.0)
        });
        messages.push(fixture::assistant(
            &format!("a{step}"),
            at,
            at + 5.0,
            calls.collect(),
        ));
    }
    messages
}

fn joined_run(state: &AppState) -> Result<(Arc<Block>, usize), String> {
    let blocks = state.blocks();
    let runs: Vec<&Arc<Block>> = blocks
        .iter()
        .filter(|block| matches!(block.kind, BlockKind::ToolRun(_)))
        .collect();
    match runs.as_slice() {
        [run] => match &run.kind {
            BlockKind::ToolRun(joined) => Ok((Arc::clone(run), joined.calls.len())),
            _ => Err("not a run".to_string()),
        },
        other => Err(format!("{} runs", other.len())),
    }
}

#[test]
fn joined_runs_are_built_once_per_change_not_once_per_frame() -> Result<(), String> {
    let mut state = fixture::ready();
    fixture::load(&mut state, steps(150));
    let (first, calls) = joined_run(&state)?;
    assert_eq!(calls, 450);
    for _ in 0..3 {
        let (frame, _) = joined_run(&state)?;
        assert!(Arc::ptr_eq(&first, &frame), "a frame rebuilt the run");
    }
    fixture::load(&mut state, steps(151));
    let (grown, calls) = joined_run(&state)?;
    assert_eq!(calls, 453);
    assert!(!Arc::ptr_eq(&first, &grown));
    Ok(())
}

#[test]
fn compact_singletons_clip_to_one_row_and_fullscreen_clicks_restore_output() -> Result<(), String> {
    for (name, label) in [
        ("shell", "shell"),
        ("bash", "shell"),
        ("mcp__docs__get", "docs › get"),
    ] {
        let mut state = fixture::ready();
        fixture::load(
            &mut state,
            vec![fixture::assistant(
                "a1",
                1_000.0,
                1_020.0,
                vec![fixture::tool_completed(
                    "call_a",
                    name,
                    json!({"command": "界".repeat(90), "description": "界".repeat(90)}),
                    "first output\nsecond output\nthird output\nlast output",
                    1_000.0,
                    1_010.0,
                )],
            )],
        );
        let blocks = state.blocks();
        let items = transcript::sequence(&blocks, &[]);
        for clickable in [false, true] {
            let theme = Theme::new(ColorTier::Mono, GlyphTier::Blocks);
            let mut renderer = Renderer::new(theme);
            renderer.set_clickable(clickable);
            let full_rows = renderer.measure(&items, 5_000.0, 32);
            assert_eq!(
                full_rows, 7,
                "full mode keeps the wrapped header and preview for {name}"
            );
            renderer.set_compact(true);
            let total = renderer.measure(&items, 5_000.0, 32);
            let rows = renderer.rows(&items, 0..total);
            assert_eq!(total, 1, "{name}, clickable={clickable}: {rows:?}");
            assert!(rows[0].to_string().contains(label), "{rows:?}");
            assert!(rows[0].to_string().ends_with(theme.overflow()), "{rows:?}");
            assert!(plasma_tui::layout::measured(&rows[0]) <= 32, "{rows:?}");
            if clickable {
                let fold = renderer.targets(&items, 0..total)[0]
                    .clone()
                    .ok_or("the compact row is clickable")?;
                renderer.toggle(fold.clone());
                let open = renderer.measure(&items, 5_000.0, 32);
                assert!(
                    renderer
                        .rows(&items, 0..open)
                        .iter()
                        .any(|row| row.to_string().contains("last output"))
                );
                renderer.toggle(fold);
                assert_eq!(renderer.measure(&items, 5_000.0, 32), 1);
            }
        }
    }
    Ok(())
}

#[test]
fn grouped_summary_shows_chevron_across_tiers_and_toggles_with_click_and_expand_all()
-> Result<(), String> {
    let mut state = fixture::ready();
    answer(&mut state, read_b());
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);
    let summary = "ran 2 commands, read 2 files, called endurance 2 times";

    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            let mut renderer = Renderer::new(theme);
            renderer.set_compact(true);
            renderer.set_clickable(true);

            let total = renderer.measure(&items, 5_000.0, 120);
            let collapsed: Vec<String> = renderer
                .rows(&items, 0..total)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            let row = collapsed
                .iter()
                .find(|l| l.contains(summary))
                .ok_or("missing collapsed summary")?;
            assert!(
                row.ends_with(theme.chevron(false)),
                "{color:?} {glyphs:?}: {row:?}"
            );

            let fold = collapsed
                .iter()
                .position(|l| l.contains(summary))
                .and_then(|i| renderer.targets(&items, 0..total)[i].clone())
                .ok_or("missing summary fold target")?;
            renderer.toggle(fold.clone());
            let open_total = renderer.measure(&items, 5_000.0, 120);
            let open_rows: Vec<String> = renderer
                .rows(&items, 0..open_total)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            let open_summary = open_rows
                .iter()
                .find(|l| l.contains(summary))
                .ok_or("missing open summary")?;
            assert!(
                open_summary.ends_with(theme.chevron(true)),
                "{color:?} {glyphs:?}: {open_summary:?}"
            );
            let nested = open_rows
                .iter()
                .find(|l| l.contains("pwd"))
                .ok_or("missing nested command")?;
            assert_eq!(
                nested.len() - nested.trim_start().len(),
                open_summary.len() - open_summary.trim_start().len() + 2
            );

            renderer.toggle(fold);
            let reclosed_total = renderer.measure(&items, 5_000.0, 120);
            let reclosed: Vec<String> = renderer
                .rows(&items, 0..reclosed_total)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            assert!(
                reclosed
                    .iter()
                    .find(|l| l.contains(summary))
                    .is_some_and(|l| l.ends_with(theme.chevron(false)))
            );

            // Ctrl+O (`set_expand_all`) opens the grouped summary and exposes call outputs.
            renderer.set_expand_all(true);
            let exp_total = renderer.measure(&items, 5_000.0, 120);
            let exp_rows: Vec<String> = renderer
                .rows(&items, 0..exp_total)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            assert!(
                exp_rows
                    .iter()
                    .find(|l| l.contains(summary))
                    .is_some_and(|l| l.ends_with(theme.chevron(true))),
                "{exp_rows:#?}"
            );
            assert!(exp_rows.iter().any(|l| l.contains("ok")), "{exp_rows:#?}");

            renderer.set_expand_all(false);
            assert_eq!(renderer.measure(&items, 5_000.0, 120), total);
        }
    }
    Ok(())
}

#[test]
fn mixed_runs_in_fullscreen_compact_mode_keep_diffs_user_shells_and_failures_visible()
-> Result<(), String> {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);

    let edit_part = |id: &str| plasma_protocol::AssistantPart::Tool {
        id: id.into(),
        name: "edit".into(),
        executed: Some(true),
        state: plasma_protocol::ToolState::Completed {
            input: json!({"path": "src/lib.rs"}),
            content: vec![plasma_protocol::ToolContent::Text {
                text: "edited".into(),
            }],
            metadata: Some(json!({
                "files": [{
                    "file": "src/lib.rs",
                    "status": "modified",
                    "additions": 1,
                    "deletions": 1,
                    "patch": "@@ -1,1 +1,1 @@\n-old_line();\n+new_line();\n"
                }]
            })),
        },
        time: plasma_protocol::MessageTime {
            created: 1_100.0,
            completed: Some(1_200.0),
        },
    };

    let setup_renderer = |state: &AppState| {
        let mut renderer = Renderer::new(theme);
        renderer.set_compact(true);
        renderer.set_clickable(true);
        rows(state, &mut renderer)
    };

    // 1. [read, edit]: quiet read stays 1 clipped row; edit diff stays visible at col 1/3 (no `▸`).
    let mut s_diff = fixture::ready();
    fixture::load(
        &mut s_diff,
        vec![fixture::assistant(
            "a1",
            1_000.0,
            1_300.0,
            vec![
                fixture::tool_completed(
                    "r1",
                    "read",
                    json!({"path": "a.rs"}),
                    "contents",
                    1_000.0,
                    1_050.0,
                ),
                edit_part("e1"),
            ],
        )],
    );
    let diff_rows = setup_renderer(&s_diff);
    assert!(
        !diff_rows.iter().any(|l| l.contains(theme.chevron(false))),
        "{diff_rows:#?}"
    );
    assert!(
        diff_rows.iter().any(|l| l.starts_with(" ● read a.rs")),
        "{diff_rows:#?}"
    );
    assert!(
        diff_rows.iter().any(|l| l.starts_with("   - old_line();")),
        "{diff_rows:#?}"
    );
    assert!(
        diff_rows.iter().any(|l| l.starts_with("   + new_line();")),
        "{diff_rows:#?}"
    );

    // 2. [read, shell with non-zero exit] and [read, shell Error]: ungrouped & error diagnostic visible.
    for (id, failed, meta, output, expected) in [
        (
            "f_exit",
            false,
            json!({"exit": 2}),
            "command failed\nExit code: 2",
            "exit 2",
        ),
        (
            "f_err",
            true,
            json!({}),
            "permission denied",
            "permission denied",
        ),
    ] {
        let mut s_fail = fixture::ready();
        fixture::load(
            &mut s_fail,
            vec![fixture::assistant(
                "a1",
                1_000.0,
                1_300.0,
                vec![
                    fixture::tool_completed(
                        "r1",
                        "read",
                        json!({"path": "a.rs"}),
                        "ok",
                        1_000.0,
                        1_050.0,
                    ),
                    fixture::tool_with_facts(
                        id,
                        "shell",
                        json!({"command": "false"}),
                        failed,
                        output,
                        meta,
                    ),
                ],
            )],
        );
        let fail_rows = setup_renderer(&s_fail);
        assert!(
            !fail_rows.iter().any(|l| l.contains(theme.chevron(false))),
            "{fail_rows:#?}"
        );
        assert!(
            fail_rows.iter().any(|l| l.starts_with(" ● read a.rs")),
            "{fail_rows:#?}"
        );
        assert!(
            fail_rows.iter().any(|l| l.contains(expected)),
            "{fail_rows:#?}"
        );
    }

    // 3. [read, user `!` shell (`shell_1`)]: ungrouped & user shell stdout remains visible.
    let mut s_user_shell = fixture::ready();
    fixture::load(
        &mut s_user_shell,
        vec![fixture::assistant(
            "a1",
            1_000.0,
            1_300.0,
            vec![
                fixture::tool_completed(
                    "r1",
                    "read",
                    json!({"path": "a.rs"}),
                    "ok",
                    1_000.0,
                    1_050.0,
                ),
                fixture::tool_completed(
                    "shell_1",
                    "shell",
                    json!({"command": "echo hi"}),
                    "hi from user shell",
                    1_100.0,
                    1_200.0,
                ),
            ],
        )],
    );
    let user_shell_rows = setup_renderer(&s_user_shell);
    assert!(
        !user_shell_rows
            .iter()
            .any(|l| l.contains(theme.chevron(false))),
        "{user_shell_rows:#?}"
    );
    assert!(
        user_shell_rows
            .iter()
            .any(|l| l.contains("hi from user shell")),
        "{user_shell_rows:#?}"
    );

    // 4. > CALL_ROWS (6 quiet reads + edit diff + failed shell at indices 6..7):
    //    excess quiet read folds into `+1 more  1 read  click to expand`, while diff & failure stay visible.
    let mut calls: Vec<plasma_protocol::AssistantPart> = (0..6)
        .map(|i| {
            fixture::tool_completed(
                &format!("r{i}"),
                "read",
                json!({"path": format!("f{i}.rs")}),
                "ok",
                1_000.0 + f64::from(i) * 10.0,
                1_005.0 + f64::from(i) * 10.0,
            )
        })
        .collect();
    calls.push(edit_part("e_tail"));
    calls.push(fixture::tool_with_facts(
        "s_tail",
        "shell",
        json!({"command": "cargo test"}),
        false,
        "test failed\nExit code: 2",
        json!({"exit": 2}),
    ));
    let mut s_long = fixture::ready();
    fixture::load(
        &mut s_long,
        vec![fixture::assistant("a1", 1_000.0, 2_000.0, calls)],
    );
    let long_rows = setup_renderer(&s_long);
    assert!(
        long_rows
            .iter()
            .any(|l| l.contains("+1 more  1 read  click to expand")),
        "{long_rows:#?}"
    );
    assert!(
        long_rows.iter().any(|l| l.starts_with("   + new_line();")),
        "{long_rows:#?}"
    );
    assert!(
        long_rows.iter().any(|l| l.contains("exit 2")),
        "{long_rows:#?}"
    );
    Ok(())
}

#[test]
fn render_summary_running_call_toggle_and_expand_all_preserve_privacy() -> Result<(), String> {
    let mut state = fixture::ready();
    answer(
        &mut state,
        fixture::tool_running(
            "c6",
            "shell",
            json!({ "command": "secret_cmd --token=xyz" }),
            1_900.0,
        ),
    );
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let mut renderer = Renderer::new(theme);
    renderer.set_compact(true);
    renderer.set_clickable(true);

    let total = renderer.measure(&items, 5_000.0, 100);
    let rows: Vec<String> = renderer
        .rows(&items, 0..total)
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    let call_idx = rows
        .iter()
        .position(|l| l.contains("shell  3.1s"))
        .ok_or(format!("missing running call: {rows:#?}"))?;
    let fold = renderer.targets(&items, 0..total)[call_idx]
        .clone()
        .ok_or("missing Fold::Call on running call")?;
    assert!(matches!(fold, plasma_tui::transcript::Fold::Call(ref id) if id == "c6"));
    renderer.toggle(fold);

    let toggled_total = renderer.measure(&items, 5_000.0, 100);
    let toggled_rows: Vec<String> = renderer
        .rows(&items, 0..toggled_total)
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(
        toggled_rows
            .iter()
            .any(|l| l.contains("ran 2 commands, read 1 file, called endurance 2 times")),
        "{toggled_rows:#?}"
    );
    assert!(
        !toggled_rows.iter().any(|l| l.contains("secret_cmd")),
        "running call must stay private even when toggled: {toggled_rows:#?}"
    );

    renderer.set_expand_all(true);
    let exp_total = renderer.measure(&items, 5_000.0, 100);
    let exp_rows: Vec<String> = renderer
        .rows(&items, 0..exp_total)
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(
        exp_rows.iter().any(|l| l.contains(theme.chevron(true))),
        "{exp_rows:#?}"
    );
    assert!(
        !exp_rows.iter().any(|l| l.contains("secret_cmd")),
        "running call must stay private under expand_all: {exp_rows:#?}"
    );
    Ok(())
}

#[test]
fn grouped_summary_keeps_chevron_and_rails_at_narrow_width() -> Result<(), String> {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("u1", "go", 900.0),
            fixture::assistant(
                "a1",
                1_000.0,
                1_500.0,
                vec![
                    fixture::tool_completed(
                        "c1",
                        "shell",
                        json!({ "command": "ls" }),
                        "ok",
                        1_000.0,
                        1_100.0,
                    ),
                    fixture::tool_completed(
                        "c2",
                        "read",
                        json!({ "path": "a.rs" }),
                        "ok",
                        1_100.0,
                        1_200.0,
                    ),
                    fixture::tool_completed(
                        "c3",
                        "mcp__endurance__ticket_get",
                        json!({}),
                        "ok",
                        1_200.0,
                        1_300.0,
                    ),
                    fixture::tool_completed(
                        "c4",
                        "grep",
                        json!({ "pattern": "fn" }),
                        "ok",
                        1_300.0,
                        1_400.0,
                    ),
                ],
            ),
        ],
    );
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);

    for color in [ColorTier::TrueColor, ColorTier::Mono] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyphs);
            let mut renderer = Renderer::new(theme);
            renderer.set_compact(true);
            renderer.set_clickable(true);

            let total = renderer.measure(&items, 5_000.0, 40);
            let collapsed: Vec<String> = renderer
                .rows(&items, 0..total)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            let summary_idx = collapsed
                .iter()
                .position(|l| l.contains("ran 1 command"))
                .ok_or(format!("missing 40-col summary: {collapsed:#?}"))?;
            let row = &collapsed[summary_idx];
            assert!(
                plasma_tui::layout::measure(row) <= 40,
                "{color:?} {glyphs:?}: {row:?}"
            );
            assert!(
                row.starts_with(&format!(" {} ", theme.check())),
                "{color:?} {glyphs:?}: {row:?}"
            );
            assert!(
                row.ends_with(&format!("  {}", theme.chevron(false))),
                "{color:?} {glyphs:?}: {row:?}"
            );
            assert!(
                row.contains(theme.overflow()),
                "{color:?} {glyphs:?}: {row:?}"
            );
            assert!(row.contains("0.4s"), "{color:?} {glyphs:?}: {row:?}");

            let fold = renderer.targets(&items, 0..total)[summary_idx]
                .clone()
                .ok_or("missing Fold::Item on 40-col summary")?;
            renderer.toggle(fold.clone());

            let open_total = renderer.measure(&items, 5_000.0, 40);
            let open_rows: Vec<String> = renderer
                .rows(&items, 0..open_total)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            let open_summary = open_rows
                .iter()
                .find(|l| l.contains("ran 1 command"))
                .ok_or(format!("missing open summary: {open_rows:#?}"))?;
            assert!(
                plasma_tui::layout::measure(open_summary) <= 40,
                "{color:?} {glyphs:?}: {open_summary:?}"
            );
            assert!(
                open_summary.starts_with(&format!(" {} ", theme.check())),
                "{color:?} {glyphs:?}: {open_summary:?}"
            );
            assert!(
                open_summary.ends_with(&format!("  {}", theme.chevron(true))),
                "{color:?} {glyphs:?}: {open_summary:?}"
            );
            assert!(
                open_summary.contains(theme.overflow()),
                "{color:?} {glyphs:?}: {open_summary:?}"
            );
            assert!(
                open_summary.contains("0.4s"),
                "{color:?} {glyphs:?}: {open_summary:?}"
            );
            let nested_cmd = open_rows
                .iter()
                .find(|l| l.contains("shell"))
                .ok_or(format!("missing nested shell row: {open_rows:#?}"))?;
            assert!(plasma_tui::layout::measure(nested_cmd) <= 40);
            assert!(
                nested_cmd.starts_with(&format!("   {} ", theme.check())),
                "nested col-3 rail: {nested_cmd:?}"
            );

            renderer.toggle(fold);
            let reclosed_total = renderer.measure(&items, 5_000.0, 40);
            assert_eq!(reclosed_total, total);

            renderer.set_expand_all(true);
            let exp_total = renderer.measure(&items, 5_000.0, 40);
            let exp_rows: Vec<String> = renderer
                .rows(&items, 0..exp_total)
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            assert!(
                exp_rows
                    .iter()
                    .find(|l| l.contains("ran 1 command"))
                    .is_some_and(|l| plasma_tui::layout::measure(l) <= 40
                        && l.ends_with(&format!("  {}", theme.chevron(true)))),
                "{exp_rows:#?}"
            );
            renderer.set_expand_all(false);
            assert_eq!(renderer.measure(&items, 5_000.0, 40), total);
        }
    }
    Ok(())
}
