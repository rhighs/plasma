//! Compact tool calls: the steps of one answer fold to one summary row that
//! names what ran, open on click, and the calls still running show under it.

mod common;

use common as fixture;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Fold, Renderer};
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

#[test]
fn the_steps_of_one_answer_fold_to_what_they_did_and_open_on_click() {
    let mut state = fixture::ready();
    answer(
        &mut state,
        fixture::tool_completed(
            "c6",
            "read",
            json!({ "path": "b.rs" }),
            "ok",
            1_900.0,
            2_000.0,
        ),
    );
    let blocks = state.blocks();
    let runs: Vec<usize> = blocks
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

        let id = blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::ToolRun(_)))
            .map(|b| b.id.clone());
        if let Some(id) = id {
            renderer.toggle(Fold::Item(id));
        }
        let open = rows(&state, &mut renderer);
        assert!(
            open.iter().any(|l| l.contains("pwd")),
            "a click lists every call: {open:#?}"
        );
    }

    let mut full = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
    let shown = rows(&state, &mut full);
    assert!(
        !shown.iter().any(|l| l.contains("ran 2 commands")),
        "full mode lists calls: {shown:#?}"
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
    assert!(shown.iter().any(|l| l.contains("cargo test")), "{shown:#?}");
}

#[test]
fn a_server_called_once_is_named_without_a_count() {
    let mut state = fixture::ready();
    answer(
        &mut state,
        fixture::tool_completed(
            "c6",
            "mcp__memory__memory_search",
            json!({}),
            "ok",
            1_900.0,
            2_000.0,
        ),
    );
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
    renderer.set_compact(true);
    let shown = rows(&state, &mut renderer);
    assert!(
        shown
            .iter()
            .any(|l| l
                .contains("ran 2 commands, read 1 file, called endurance 2 times, called memory ")),
        "{shown:#?}"
    );
    assert!(!shown.iter().any(|l| l.contains("1 time")), "{shown:#?}");
}

#[test]
fn an_open_summary_keeps_its_row_on_top_and_a_click_there_collapses_it() -> Result<(), String> {
    let mut state = fixture::ready();
    answer(
        &mut state,
        fixture::tool_completed(
            "c6",
            "read",
            json!({ "path": "b.rs" }),
            "ok",
            1_900.0,
            2_000.0,
        ),
    );
    let blocks = state.blocks();
    let items = transcript::sequence(&blocks, &[]);
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
    renderer.set_compact(true);
    renderer.set_clickable(true);
    let view = |renderer: &mut Renderer| {
        let total = renderer.measure(&items, 5_000.0, 100);
        let rows: Vec<String> = renderer
            .rows(&items, 0..total)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        (rows, renderer.targets(&items, 0..total))
    };
    let summary = "ran 2 commands, read 2 files, called endurance 2 times";
    let fold = |rows: &[String], targets: &[Option<Fold>]| {
        rows.iter()
            .position(|l| l.contains(summary))
            .and_then(|i| targets[i].clone())
    };
    let (rows, targets) = view(&mut renderer);
    let header = fold(&rows, &targets).ok_or(format!("the summary row is clickable: {rows:#?}"))?;
    renderer.toggle(header);
    let (rows, targets) = view(&mut renderer);
    assert!(rows.iter().any(|l| l.contains("pwd")), "{rows:#?}");
    let header =
        fold(&rows, &targets).ok_or(format!("the open run keeps its summary row: {rows:#?}"))?;
    renderer.toggle(header);
    let (rows, _) = view(&mut renderer);
    assert!(!rows.iter().any(|l| l.contains("pwd")), "{rows:#?}");
    assert!(rows.iter().any(|l| l.contains(summary)), "{rows:#?}");
    Ok(())
}
