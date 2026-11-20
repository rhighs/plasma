//! Compact tool calls: the steps of one answer fold to one summary row that
//! names what ran, open on click, and the calls still running show under it.

mod common;

use common as fixture;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{AppState, BlockKind};
use serde_json::json;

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
        let theme = Theme::new(ColorTier::TrueColor, glyphs, true);
        let mut renderer = Renderer::new(theme);
        renderer.set_compact(true);
        let shown = rows(&state, &mut renderer);
        let summary = format!(
            "{} ran 2 commands, read 2 files, called endurance 2 times",
            theme.check()
        );
        assert!(shown.iter().any(|l| l.contains(&summary)), "{shown:#?}");
        assert!(!shown.iter().any(|l| l.contains("pwd")), "{shown:#?}");
    }
    let mut full = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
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
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
    renderer.set_compact(true);
    let shown = rows(&state, &mut renderer);
    assert!(
        shown
            .iter()
            .any(|l| l.contains("ran 2 commands, read 1 file, called endurance 2 times")),
        "{shown:#?}"
    );
    assert!(
        shown.iter().any(|l| l.contains("shell · 3.1s")),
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
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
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
